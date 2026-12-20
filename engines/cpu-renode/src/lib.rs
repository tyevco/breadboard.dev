//! CPU engine backed by a headless Renode process driven through its
//! External Control API.
//!
//! # How time is controlled
//!
//! Renode is started paused (`--disable-xwt --console --port -1`: no TCP
//! monitor, no GUI; its console reads only the engine's stdin pipe) with a
//! generated script that creates the machine, loads the platform and the
//! ELF, and connects Renode's External Control client to the engine's
//! listener on `127.0.0.1` (`emulation CreateExternalControlClient`; a
//! reverse connection, so nothing listens on Renode's side, ADR-015 D5 and
//! [`ec`]). The engine then only ever sends
//! `RUN_FOR(n ns)` calls that end on the grant lattice: Renode's global
//! quantum [`RenodeConfig::quantum`] (`L`, ADR-003 D2), which the engine
//! declares through [`bbcore::Engine::grant_lattice`]. `RUN_FOR` returns once
//! Renode has paused again, so Renode never runs between grants and its
//! virtual time never passes the grant. [`RenodeConfig::verify`] cross-checks
//! Renode's virtual time (`GET_TIME`) and the output pin states
//! (`GPIO GET_STATE`) against what the engine tracked, and a mismatch is a
//! protocol error. The checks are pure reads, so they never change results;
//! [`Verify`] picks how often they run (ADR-003 D1.2).
//!
//! The emulation always runs with `emulation SetGlobalAdvanceImmediately
//! true` (ADR-003 D1.1). Without it Renode sleeps on the host while the CPU
//! is in WFI and then skips instructions by the host's measured sleep time
//! (`BaseCPU.cs`), which is a host-timing dependence. It is not optional.
//!
//! Known bad ideas: never let Renode's virtual time run ahead of the kernel
//! grant; never `start` the emulation and try to catch up; never end a
//! `RUN_FOR` off the lattice.
//!
//! # Why the lattice (ADR-003 D2)
//!
//! Renode's results depend on its sequence of sync points: one every global
//! quantum, plus wherever a timer limit stops a sleeping CPU. A `RUN_FOR` that
//! ends between two of them shifts every later one. When every `RUN_FOR` ends
//! on a multiple of the quantum, the sync points are the same whatever the
//! grant partition, so the results depend on `L` alone. `L` is run
//! configuration (`bb run --renode-quantum`), like the seed: it is the
//! firmware-timing, edge-stamp and input resolution.
//!
//! # Edges
//!
//! Each output pin has a GPIO state-change callback registered over the
//! External Control API. Renode stamps every change with
//! `MasterTimeSource.ElapsedVirtualTime` (`GPIOPort.cs`), the sync point that
//! opens the slice in which the write executed: the true instruction time
//! lies in `[stamp, next sync point)`, so stamps are slice accurate. The
//! engine reports the stamp `s` (ns, converted to fs) by the lattice +1 fs
//! rule, which depends only on `s` and `L`, never on where grants end:
//!
//! 1. `s` a multiple of `L`: the write happened after the re-sync at `s`, and
//!    the engine reports `s + 1 fs`.
//! 2. otherwise `s` is a limit-driven sync point (a timer expiry that stopped
//!    a sleeping CPU) and the engine reports `s` exactly.
//! 3. a change stamped exactly at the grant end `g` (a lattice point) belongs
//!    to the next grant by rule 1: the engine carries it over, reports the
//!    old level at `g` and the change at `g + 1 fs` in the next grant
//!    (counted in [`RenodeEngine::carried_edges`]).
//! 4. so a write that genuinely happens on a lattice point is reported 1 fs
//!    late (an accepted convention).
//!
//! Every change of a grant is reported as an ordered trace
//! ([`bbcore::Engine::read_output_trace`], ADR-003 D3), with any number of
//! edges per pin, so the engine's `t_safe` is [`Time::MAX`] ("I report
//! everything", D4): the grant length is set by the kernel (`max_quantum`,
//! the loop cap), never by the firmware. Two changes of one pin stamped in
//! the same slice would get the same time and are a protocol error (lower
//! `--renode-quantum`); the same holds in any partition. Stamps before the
//! previous boundary or after the grant are protocol errors.
//!
//! # Inputs
//!
//! Renode can observe an external input only at a sync point. An input
//! transition at time `t` therefore takes effect at `ceil_L(t)`, the first
//! lattice point at or after `t`, and never earlier. Transitions delivered
//! before an advance (`edge_time` inside the coming grant) are queued; the
//! advance is split into `RUN_FOR` segments that end at each distinct
//! `ceil_L(t)`, and `GPIO SET_STATE` is sent, in delivery order, while Renode
//! is paused there. Every segment ends on the lattice at or before the grant,
//! so this is not a free-run. A transition delivered at a boundary
//! (`edge_time <= now`) takes effect at once, at `now`.
//!
//! ADC inputs ([`PinDirection::Adc`], ADR-003 D6): the producer pushes
//! `Analog` values at lattice points, and
//! [`bbcore::Engine::apply_input_trace`] takes each entry's time from the
//! trace, because an `Analog` value carries none. Only Breadboard's ADC
//! models take them; Renode's stock ADC path (`SetValue` while paused on
//! the lattice point, `bb run --adc-model stock`) was removed in Phase 2 H6
//! (ADR-015 D9), and [`RenodeEngine::start`] refuses an ADC input on any
//! other platform.
//!
//! On Breadboard's STM32F072 ([`Platform::Stm32f072Bb`], ADR-005) the ADC
//! model reads its inputs only at its own sample instants, which are clock
//! limits. There the pushes are **timed inputs**: the engine collects them
//! and, before its next `RUN_FOR`, writes them in one batch (one
//! `SYSTEM_BUS` write) to the model's host port ([`BB_ADC_PORT_ADDRESS`]);
//! a sample at `s` reads the latest entry with `t < s`. No `RUN_FOR` is
//! split for them, and the pin is a sampled input
//! ([`bbcore::Engine::input_is_sampled`], ADR-005 D3), so a quiet grant does
//! not stop at a push. The cross-check reads the port's per-channel value
//! and its error word (a timed input that came too late for a sample).
//!
//! On Breadboard's nRF52840 ([`Platform::Nrf52840Bb`], ADR-008 D1-D4) pins
//! are [`PinSpec::nrf`] (`P0.13` -> `gpio0` pin 13). Renode ignores the
//! GPIO DRIVE field and keeps direction static for the kernel, so the
//! engine audits `PIN_CNF` of the pins in [`RenodeConfig::pin_cnf_audit`]:
//! mid-run, through a peripheral write hook on DIR/DIRSET/DIRCLR and
//! `PIN_CNF` whose writes become `log` records at their own virtual time
//! ([`bbcore::Engine::drain_logs`]), and at the end of the run (a pure read,
//! [`RenodeEngine::pin_cnf_findings`]).
//!
//! # Determinism
//!
//! Renode is deterministic for a single machine given the same ELF, platform,
//! quantum and lattice-aligned `RUN_FOR` calls. The engine fixes everything
//! it can: `emulation SetSeed`, `emulation SetGlobalQuantum` (= `quantum`),
//! `emulation SetGlobalSerialExecution true`,
//! `emulation SetGlobalAdvanceImmediately true`, an offline platform file (no
//! SVD download) and a fixed machine name. GPIO events are acknowledged
//! inline on a single connection, so they are seen in emulation order.
//!
//! # Lookahead (ADR-003 D5)
//!
//! With [`LookaheadCfg::plugin`] the engine loads `platforms/bb_lookahead.cs`,
//! a read-only register block mapped at [`LookaheadCfg::address`], and arms
//! it from the generated script. One `SYSTEM_BUS` read of 8 dwords (a Query)
//! returns what Renode's own WFI fast-forward uses: whether the CPU is in
//! WFI, whether the NVIC has a pending exception or a synced-state action is
//! queued, whether the CPU is halted, the clock source's `NearestLimitIn` and
//! its time. While the CPU sleeps with nothing pending, nothing executes
//! before that limit, so [`bbcore::Engine::quiet_until`] returns
//! `clock + NearestLimitIn` ([`LookaheadCfg::enabled`]); otherwise it returns
//! `now` (no promise). The block is inert: its reads are pure, the WFI hook
//! it adds changes no tlib setting (the NVIC registers one of its own), and
//! firmware accesses to it are ignored and logged.
//!
//! The advance that follows a promise is audited: an output change before
//! the promise, or a WFI exit before it (the plugin latches the time of the
//! first exit since the previous Query), is [`EngineError::PromiseBroken`].
//! A startup self-test (one machine, one `TranslationCPU`, one NVIC, both
//! reflected fields present, no host backends) that fails leaves the engine
//! without promises: the board falls back to the loop cap.
//!
//! Renode 1.17.0's monitor `include` only compiles C# sources (about 1.6 s
//! per run). The engine therefore compiles the block once with Renode's own
//! compiler (`AdHocCompiler`, so the assembly matches the installed Renode),
//! caches the assembly ([`LookaheadCfg::cache_dir`], keyed by a hash of the
//! source and the Renode install) and loads it with `TypeManager.ScanFile`
//! from a generated Python snippet in later runs (ADR-003 Amendment 8).

//!
//! # Startup (ADR-004)
//!
//! A fresh Renode is started with [`renode_command`]: `DOTNET_TieredPGO=0`
//! (Part A) and kill-on-parent-death, plus the cached .NET multi-core JIT
//! startup profile for its Renode and platform (Amendment 6; the first run
//! for a key gathers it). With [`RenodeConfig::pool`] the
//! engine first asks a warm Renode pool for a process ([`pool`], Part B);
//! the rest of the engine does not depend on where its Renode came from.
//!
//! # The held drive (ADR-003 Amendment 13)
//!
//! [`Drive::Held`] is a second way to advance Renode, for runs whose every
//! grant is one lattice cell (the one-cell references; [`held_eligible`]
//! decides which runs may use it). Instead of one blocking `RUN_FOR` per
//! advance, the engine registers External Control's time-elapsed callback
//! (command 7) once per connection, sends one `RUN_FOR` per chunk of
//! [`RenodeConfig::held_chunk_cells`] cells without waiting for its answer,
//! and lets Renode hold itself at every lattice point inside it: the
//! callback's event blocks Renode's sync phase until the engine answers it.
//! `advance_to(g)` answers the hold at `now`, if one is open, and returns
//! once Renode is held at exactly `g`, every GPIO event of the cell
//! received. The exchange at `g` (input `SET_STATE`s, host-port reads and
//! writes, the cross-checks) runs as nested requests while Renode is held,
//! so no call site of the `RUN_FOR` drive changes. The sync points, the
//! instruction budget, the input instants and the stamps are those of the
//! `RUN_FOR` drive; the one difference is the order of bb's boundary work
//! against Renode's own synced-state actions due at `g` ("The order at a
//! boundary"), which the committed boards do not see and which the reset
//! fence guards for firmware resets.
//!
//! The rules the drive keeps: a held run never leases from a pool; it
//! gives no lookahead promise; it reconnects only at chunk starts, while
//! Renode is paused, and registers the callback again on the new
//! connection; [`bbcore::Engine::end_of_run`] first checks that the run
//! ended at the [`RenodeConfig::run_end`] it was started with, then
//! answers the last hold and waits for the last chunk's `RUN_FOR`, so
//! Renode is paused at the end as after the `RUN_FOR` drive; and with a
//! chunk in flight the engine never closes or replaces its connection
//! (Renode would first run on past the grant and then deadlock): `Drop`
//! kills Renode and keeps its work directory.
//!
//! # The in-process transport (the librenode trial)
//!
//! With [`RenodeConfig::transport`] [`Transport::Inproc`] (Renode 1.17.1 or
//! later) the engine runs Renode inside this process through librenode
//! instead of a child over TCP ([`inproc`]). The session, the setup and
//! every request, answer, hold and event are the same code; there is no
//! listener, no pool lease, no JIT startup profile and no reconnect, and
//! "killing Renode" with a held chunk in flight means leaving it stopped
//! (its host thread parked) while the process exits around it.

pub mod console;
pub mod ec;
pub mod gdb;
pub mod inproc;
pub mod manager;
pub mod pool;
pub mod protocol;
pub mod version;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use bbcore::time::FS_PER_NS;
use bbcore::{Engine, EngineError, Level, PinSignal, PinSignals, Time, Transition};

pub use inproc::Transport;
pub use protocol::BadAck;
use protocol::{Client, ProtocolError};

/// Name this engine reports through [`bbcore::Engine::name`] by default.
pub const ENGINE_NAME: &str = "renode";

/// Platform file written next to the generated script by default. See the
/// file itself for why the stock `platforms/cpus/stm32f103.repl` is wrapped.
pub const STM32F103_OFFLINE_REPL: &str = include_str!("../platforms/stm32f103-offline.repl");

/// Renode's virtual-time resolution.
pub const RENODE_RESOLUTION: Time = Time::from_ns(1);

/// The largest quiet promise, in ns, that [`bbcore::Engine::quiet_until`]
/// returns: the last whole nanosecond [`Time`] can hold (about 18 446 s).
/// A promise further away (an nRF TIMER past its compare never wraps; an
/// RTC with a large prescaler) is clamped to it instead of overflowing in
/// `Time::from_ns` (ADR-008 D6). A shorter promise is always honest, and
/// the kernel caps every grant at `--max-quantum` anyway, so the clamp
/// changes no grant.
pub const MAX_PROMISE_NS: u64 = Time::MAX.as_fs() / FS_PER_NS;

/// A promise of `p_ns` (Renode virtual time) as a [`Time`], clamped to
/// [`MAX_PROMISE_NS`].
fn promise_time(p_ns: u64) -> Time {
    Time::from_ns(p_ns.min(MAX_PROMISE_NS))
}

/// Source of the lookahead register block (ADR-003 D5), mapped when
/// [`LookaheadCfg::plugin`] is set.
pub const BB_LOOKAHEAD_CS: &str = include_str!("../platforms/bb_lookahead.cs");

/// Source of `Timers.BbStm32Timer`, STM32_Timer plus TRGO (ADR-005 D1.2).
pub const BB_STM32_TIMER_CS: &str = include_str!("../platforms/bb_stm32_timer.cs");

/// Source of `Analog.BbStm32F0Adc` and `Miscellaneous.BbAdcHostPort`, the
/// STM32F0 ADC model and its host port (ADR-005 D1-D5).
pub const BB_STM32F0_ADC_CS: &str = include_str!("../platforms/bb_stm32f0_adc.cs");

/// Source of `Analog.BbNrf52Saadc`, `Miscellaneous.BbSaadcHostPort` and
/// `Miscellaneous.BbUartLog`: the nRF52840 SAADC model, its host port and
/// the UARTE tap (ADR-008 D7, D8).
pub const BB_NRF52_SAADC_CS: &str = include_str!("../platforms/bb_nrf52_saadc.cs");

/// Source of `Miscellaneous.BbNrf52Pwm`, `BbNrf52Temp`, `BbNrf52Nvmc` and
/// `BbNrf52HostPort`: the nRF52840 PWM model, the TEMP and NVMC stand-ins
/// and their host port (ADR-008 D9, Amendment 9).
pub const BB_NRF52_PWM_CS: &str = include_str!("../platforms/bb_nrf52_pwm.cs");

/// Source of `Miscellaneous.BbNrf52State`: the nRF52840 CPU state outputs
/// `#run`, `#hfxo`, `#nvmc` and `#saadc` (ADR-009 D4, milestone P3). Not in
/// the platform's `.repl`: the engine maps it (`bbState`) only on a run that
/// binds a state output.
pub const BB_NRF52_STATE_CS: &str = include_str!("../platforms/bb_nrf52_state.cs");

/// Breadboard's nRF52840 POWER (`Miscellaneous.BbNrf52Power`, ADR-009 D6,
/// Phase 2 P4): POFCON, EVENTS_POFWARN and its interrupt, RESETREAS and
/// GPREGRET around Renode's sealed `NRF_CLOCK`, which it wraps at the shared
/// POWER/CLOCK base; `nrf52840-bb@4`.
pub const BB_NRF52_POWER_CS: &str = include_str!("../platforms/bb_nrf52_power.cs");

/// Breadboard's STM32F072 overlay (ADR-005 D6), written next to the
/// generated script for [`Platform::Stm32f072Bb`].
pub const STM32F072_BB_REPL: &str = include_str!("../platforms/stm32f072-bb.repl");

/// Breadboard's nRF52840, platform `nrf52840-bb@4` (ADR-008 D1, D7, D8, D9):
/// Renode's stock nRF52840 without the SVD download, at 64 MIPS, with
/// Breadboard's SAADC, its host port and the UARTE tap, and (@3) the PWM
/// model, the TEMP and NVMC stand-ins and their host port. Written next to the
/// generated script for [`Platform::Nrf52840Bb`].
pub const NRF52840_BB_REPL: &str = include_str!("../platforms/nrf52840-bb.repl");

/// Bus address of `PIN_CNF[0]` of GPIO port `port` on the nRF52840 (P0 at
/// 0x50000700, P1 at 0x50000A00; nRF52840 PS v1.1 §6.9.2).
pub fn nrf_pin_cnf_address(port: u32, pin: u32) -> u64 {
    let base: u64 = if port == 0 { 0x5000_0500 } else { 0x5000_0800 };
    base + 0x200 + 4 * u64::from(pin)
}

/// nRF52840 GPIO register offsets (PS v1.1 §6.9.2): DIR, DIRSET, DIRCLR,
/// and the end of the PIN_CNF[0..31] array.
const NRF_GPIO_DIR: u64 = 0x14;
const NRF_GPIO_DIRSET: u64 = 0x18;
const NRF_GPIO_DIRCLR: u64 = 0x1C;
const NRF_GPIO_PIN_CNF: u64 = 0x200;
const NRF_GPIO_PIN_CNF_END: u64 = 0x27F;
/// `PIN_CNF` after reset: input, input buffer disconnected.
const NRF_PIN_CNF_RESET: u32 = 0x2;

/// The file in the workdir the `PIN_CNF` write hooks append to.
const PIN_CNF_WRITES: &str = "pin_cnf_writes.log";

/// Monitor name of the ADC on [`Platform::Stm32f072Bb`].
pub const BB_ADC_NAME: &str = "bbAdc";

/// Bus address of the ADC model's host port on [`Platform::Stm32f072Bb`]
/// (`bbAdcPort`, ADR-005 D5; next to the lookahead block).
pub const BB_ADC_PORT_ADDRESS: u64 = 0x5FFF_0100;

/// Monitor name of the SAADC on [`Platform::Nrf52840Bb`] (ADR-008 D7). Its
/// host port (`bbSaadcPort`) is at [`BB_ADC_PORT_ADDRESS`] too, with the
/// STM32 port's layout where they share a meaning (timed inputs, the
/// per-input latest value, the error word).
pub const BB_SAADC_NAME: &str = "bbSaadc";

/// The SAADC's host-port inputs (ADR-008 D7): AIN0-AIN7 are 0-7, VDD is 8
/// (`PSELP = VDD`, and the reference of `REFSEL = VDD1_4`).
pub const SAADC_VDD_INPUT: i32 = 8;

/// Bus address of `bbUartLog`, the UARTE0/1 tap on [`Platform::Nrf52840Bb`]
/// (ADR-008 D8).
pub const BB_UART_LOG_ADDRESS: u64 = 0x5FFF_8000;

/// SAADC host-port offsets (`bb_nrf52_saadc.cs`): the status block (error
/// word to the first refused acquisition's TACQ), the configuration, and
/// the acquisition and sample rings.
const SAADC_STATUS: u64 = 0x004;
const SAADC_STATUS_WORDS: u32 = 13;
/// The configuration words: L in ns, then the loaded and the traced input
/// masks (0x080, 0x084, 0x088).
const SAADC_CFG_LATTICE: u64 = 0x080;
const SAADC_ACQ_RING: u64 = 0x2000;
const SAADC_SAMPLE_RING: u64 = 0x3000;
const SAADC_RING: u64 = 256;
/// Error-word bit of a refused acquisition (TACQ < 2 L on a loaded input).
const SAADC_ERR_TACQ: u32 = 1 << 5;
const UART_LOG_RING: u64 = 1024;
/// The External Control event descriptor of the UART tap's line, which
/// toggles at every `\n` (and every 512th byte): the engine reads the tap
/// only in an advance that has such an event.
const UART_EVENT_DESC: i32 = 0x7FFF_0001;
/// The event descriptor of the SAADC host port's line, which toggles at
/// every ring entry and error: the engine polls the port only in an
/// advance that has such an event.
const SAADC_EVENT_DESC: i32 = 0x7FFF_0002;
/// The event descriptor of the PWM/TEMP/NVMC host port's line
/// (`bbNrfPort`, ADR-008 Amendment 9), which toggles at the first pin-ring
/// entry after the engine's last acknowledgement and at an error: the engine
/// reads the ring only in an advance that has such an event.
const PWM_EVENT_DESC: i32 = 0x7FFF_0003;
/// A UART line longer than this is logged in pieces.
const UART_LINE_MAX: usize = 1024;
/// The event descriptor of the state block's line (`bbState`, ADR-009 D4),
/// which toggles at the first ring entry after the engine's last
/// acknowledgement and at an error.
const STATE_EVENT_DESC: i32 = 0x7FFF_0004;

/// Bus address of `bbState`, the CPU state-output block of
/// [`Platform::Nrf52840Bb`] (`bb_nrf52_state.cs`, ADR-009 D4), mapped by the
/// engine on a run that binds a state output.
pub const BB_STATE_ADDRESS: u64 = 0x5FFE_0000;
/// Its ID word, `"BBST"`, error word, acknowledgement and ring (four
/// words per entry: the time in fs, low and high; the state and level).
const STATE_ID: u32 = 0x5453_4242;
const STATE_ACK: u64 = 0x00C;
/// The SYNC register: a read records a WFI entry Renode has not hooked yet
/// (`bb_nrf52_state.cs`), then returns the entries recorded; the error word
/// follows it.
const STATE_SYNC: u64 = 0x020;
const STATE_RING: u64 = 0x1000;
const STATE_RING_LEN: u64 = 2048;
const STATE_ERR_OVERFLOW: u32 = 1 << 0;
const STATE_ERR_SETUP: u32 = 1 << 1;
const STATE_ERR_FIRMWARE: u32 = 1 << 3;
/// The CPU states of ADR-009 D4 that the platform reports, in the block's
/// state numbering (`#run` 0, `#hfxo` 1, `#nvmc` 2, `#saadc` 3), and since
/// Phase 2 P4 the POWER model's outputs of ADR-009 D6 (`#pofen` 4, the
/// POFCON.THRESHOLD bits `#pofthr0..3` 5-8; `bb_nrf52_power.cs`), which the
/// state block reports from the same ring.
pub const NRF_STATES: &[&str] = &[
    "run", "hfxo", "nvmc", "saadc", "pofen", "pofthr0", "pofthr1", "pofthr2", "pofthr3",
];
/// A ring entry whose state number is at least this is an event of the
/// POWER model (ADR-009 D6), not a level change: `0x10` an EVENTS_POFWARN
/// raise, `0x11` a refused POFCON write, `0x12` an NVMC erase blocked by
/// POF; the entry's fourth word is the value (POFCON, the word written, the
/// NVMC offset).
const STATE_EVENT: u32 = 0x10;
/// The name of the POWER model's `#pofwarn` input (ADR-009 D6): its GPIO
/// input 0 on the platform's `clock` peripheral (`BbNrf52Power`).
pub const NRF_POFWARN: &str = "#pofwarn";
/// The name of the brown-out input (ADR-009 D7, Phase 2 P5): the BOR
/// comparator's output; while it is high the engine holds the machine in
/// reset (`BbNrf52Power`'s brown-out control, host register +0x24).
pub const NRF_BOR: &str = "#bor";
/// The POWER model's host registers (`bb_nrf52_power.cs`): the error word
/// at +0x0C, the first refused POFCON word at +0x18 and its time in ns at
/// +0x1C/+0x20.
const NRF_POWER_HOST: u64 = 0x4000_0F00;

/// Bus address of `bbNrfPort`, the host port of Breadboard's nRF52840 PWM,
/// TEMP and NVMC models on [`Platform::Nrf52840Bb`] (`nrf52840-bb@4`,
/// ADR-008 Amendment 9).
pub const BB_NRF_PORT_ADDRESS: u64 = 0x5FFC_0000;
/// Its ID word, `"BBNP"`.
const NRF_PORT_ID: u32 = 0x504E_4242;
/// Its error word (then the count of ring entries recorded, at +4), the
/// acknowledgement the host writes, and the pin ring (two words per entry).
const NRF_PORT_ERROR: u64 = 0x004;
const NRF_PORT_ACK: u64 = 0x00C;
const NRF_PORT_RING: u64 = 0x1000;
const NRF_PORT_RING_LEN: u64 = 8192;
/// Error bits: the ring overflowed; a firmware access to the port.
const NRF_PORT_ERR_OVERFLOW: u32 = 1 << 0;
const NRF_PORT_ERR_FIRMWARE: u32 = 1 << 3;

/// Offset of the host port's batch window (header, then `(t_ns low, t_ns
/// high | channel << 16, uV)` per entry).
const PORT_BATCH: u64 = 0x1000;
/// Words per `SYSTEM_BUS` write into the batch window (its size is 0x1000).
const PORT_BATCH_WORDS: usize = 1020;

/// Every C# source of Breadboard's Renode plugins, compiled together into
/// one cached assembly (ADR-005 D6): `(file name, source)`.
pub const PLUGIN_SOURCES: &[(&str, &str)] = &[
    ("bb_lookahead.cs", BB_LOOKAHEAD_CS),
    ("bb_stm32_timer.cs", BB_STM32_TIMER_CS),
    ("bb_stm32f0_adc.cs", BB_STM32F0_ADC_CS),
    ("bb_nrf52_saadc.cs", BB_NRF52_SAADC_CS),
    ("bb_nrf52_pwm.cs", BB_NRF52_PWM_CS),
    ("bb_nrf52_state.cs", BB_NRF52_STATE_CS),
    ("bb_nrf52_power.cs", BB_NRF52_POWER_CS),
];

/// The plugin sources every Breadboard platform declares (ADR-015 D6): the
/// lookahead block, which `bb run` maps on any platform with a feedback
/// loop. There is no shared host-port base: each host port is defined in
/// its model's own source.
pub const SHARED_PLUGINS: &[&str] = &["bb_lookahead.cs"];

/// The plugin sources whose types each platform's `.repl` instantiates, by
/// `.repl` file name (ADR-015 D6). With [`SHARED_PLUGINS`] they are what the
/// platform's content hash covers (`cli/src/platforms.rs`) and what the
/// subset compile (`tests/plugin_scope.rs`) builds alone. At run time the
/// cache still compiles every source of [`PLUGIN_SOURCES`] into one
/// assembly (ADR-005 D6).
pub const PLATFORM_PLUGINS: &[(&str, &[&str])] = &[
    ("stm32f103-offline.repl", &[]),
    (
        "stm32f072-bb.repl",
        &["bb_stm32_timer.cs", "bb_stm32f0_adc.cs"],
    ),
    (
        "nrf52840-bb.repl",
        &[
            "bb_nrf52_saadc.cs",
            "bb_nrf52_pwm.cs",
            "bb_nrf52_state.cs",
            "bb_nrf52_power.cs",
        ],
    ),
];

/// The plugin sources platform `repl` declares: [`SHARED_PLUGINS`], then its
/// own models from [`PLATFORM_PLUGINS`] (`None`: not a Breadboard platform).
pub fn platform_plugins(repl: &str) -> Option<Vec<&'static str>> {
    let own = PLATFORM_PLUGINS.iter().find(|(r, _)| *r == repl)?.1;
    Some(SHARED_PLUGINS.iter().chain(own).copied().collect())
}

/// The text of plugin source `name` (a file name of [`PLUGIN_SOURCES`]).
pub fn plugin_source(name: &str) -> Option<&'static str> {
    PLUGIN_SOURCES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, s)| *s)
}

/// Default address of the lookahead block: unused on the STM32F103.
pub const LOOKAHEAD_ADDRESS: u64 = 0x5FFF_0000;

/// Monitor name of the lookahead block on `sysbus`.
pub(crate) const LOOKAHEAD_NAME: &str = "bbLookahead";

/// CPU lookahead configuration (ADR-003 D5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LookaheadCfg {
    /// Load and arm the lookahead block. `bb run` sets it for boards whose
    /// binding graph has a feedback loop, with `--lookahead off` as well as
    /// `on`, so reference runs load the same platform.
    pub plugin: bool,
    /// Answer [`bbcore::Engine::quiet_until`] with real promises (`bb run
    /// --lookahead on`). Requires `plugin`. Off: `quiet_until` returns `now`
    /// and the block is never read after startup.
    pub enabled: bool,
    /// Bus address of the block (8 dwords); must be unused on the platform.
    pub address: u64,
    /// Where the compiled block is cached. `None`: `$BB_CACHE_DIR`, else
    /// `$XDG_CACHE_HOME/bb`, else `~/.cache/bb`, each with
    /// `renode-plugins/` appended.
    pub cache_dir: Option<PathBuf>,
}

impl Default for LookaheadCfg {
    fn default() -> LookaheadCfg {
        LookaheadCfg {
            plugin: false,
            enabled: false,
            address: LOOKAHEAD_ADDRESS,
            cache_dir: None,
        }
    }
}

/// One Query of the lookahead block: a snapshot of the register block (see
/// `platforms/bb_lookahead.cs`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct LookaheadStatus {
    /// Renode's time (ns, as tracked by the engine) when the snapshot was
    /// taken.
    pub at_ns: u64,
    /// The STATUS register.
    pub status: u32,
    /// `NearestLimitIn` in ns, if a limit exists.
    pub limit_ns: Option<u64>,
    /// Clock-source time in ns.
    pub clock_ns: u64,
    /// WFI exits since arming (wraps).
    pub wfi_exits: u32,
    /// Clock time of the first WFI exit since the previous snapshot.
    pub first_exit_ns: Option<u64>,
}

impl LookaheadStatus {
    pub const ARMED: u32 = 1 << 0;
    pub const SELF_TEST_OK: u32 = 1 << 1;
    pub const IN_WFI: u32 = 1 << 2;
    pub const NVIC_PENDING: u32 = 1 << 3;
    pub const ACTION_QUEUED: u32 = 1 << 4;
    pub const HALTED: u32 = 1 << 5;
    pub const HAS_LIMIT: u32 = 1 << 6;
    pub const FIRMWARE_ACCESS: u32 = 1 << 7;
    pub const EXITED: u32 = 1 << 8;

    fn from_words(at_ns: u64, w: &[u32]) -> Result<LookaheadStatus, EngineError> {
        if w.len() != 8 {
            return Err(EngineError::Protocol(format!(
                "lookahead block: read {} dwords, expected 8",
                w.len()
            )));
        }
        let u64_at = |i: usize| u64::from(w[i]) | (u64::from(w[i + 1]) << 32);
        let opt = |v: u64| (v != u64::MAX).then_some(v);
        Ok(LookaheadStatus {
            at_ns,
            status: w[0],
            limit_ns: opt(u64_at(1)).filter(|_| w[0] & Self::HAS_LIMIT != 0),
            clock_ns: u64_at(3),
            wfi_exits: w[5],
            first_exit_ns: opt(u64_at(6)),
        })
    }

    /// The block was armed by the generated script.
    pub fn armed(&self) -> bool {
        self.status & Self::ARMED != 0
    }

    /// The startup self-test passed.
    pub fn self_test_ok(&self) -> bool {
        self.status & Self::SELF_TEST_OK != 0
    }

    /// Self-test failure reasons (bits 16..23 of STATUS, shifted down; see
    /// `bb_lookahead.cs`), or 0.
    pub fn self_test_failures(&self) -> u32 {
        (self.status >> 16) & 0xFF
    }

    /// The quiet promise in ns: `clock + NearestLimitIn` when the CPU is in
    /// WFI with nothing pending or queued, not halted, a limit exists and
    /// the clock source agrees with Renode's time. Otherwise `None`.
    pub fn promise_ns(&self) -> Option<u64> {
        let need = Self::ARMED | Self::SELF_TEST_OK | Self::IN_WFI | Self::HAS_LIMIT;
        let veto = Self::NVIC_PENDING | Self::ACTION_QUEUED | Self::HALTED;
        if self.status & need != need || self.status & veto != 0 || self.clock_ns != self.at_ns {
            return None;
        }
        self.clock_ns.checked_add(self.limit_ns?)
    }
}

/// Counters of the lookahead machinery (wall-clock-free; for tests and the
/// run summary).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct LookaheadStats {
    /// `quiet_until` calls answered from a Query (fresh or cached).
    pub queries: u64,
    /// SYSTEM_BUS reads of the block (Queries and audits).
    pub reads: u64,
    /// Promises given (`quiet_until > now`).
    pub promises: u64,
    /// Advances audited against a promise.
    pub audits: u64,
}

/// Which platform description to load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Platform {
    /// [`STM32F103_OFFLINE_REPL`]: stock STM32F103 without the SVD download.
    Stm32f103Offline,
    /// [`STM32F072_BB_REPL`]: Renode's stock STM32F072 with Breadboard's
    /// timers (TRGO) and ADC model (ADR-005). Loads the plugin assembly
    /// before the platform, whatever [`LookaheadCfg::plugin`] says.
    Stm32f072Bb,
    /// [`NRF52840_BB_REPL`]: Renode's stock nRF52840 without the SVD
    /// download, at 64 MIPS, with Breadboard's SAADC, UARTE tap, PWM, TEMP
    /// and NVMC (`nrf52840-bb@4`, ADR-008 D1, D7-D9). Loads the plugin assembly
    /// before the platform.
    Nrf52840Bb,
    /// A path understood by Renode's `LoadPlatformDescription`, e.g. the stock
    /// `platforms/cpus/stm32f103.repl` (relative to the Renode install) or an
    /// absolute path.
    Repl(String),
}

impl Platform {
    /// The platform names types from Breadboard's plugin assembly, which
    /// must then be loaded before `LoadPlatformDescription`.
    pub fn needs_plugins(&self) -> bool {
        matches!(self, Platform::Stm32f072Bb | Platform::Nrf52840Bb)
    }
}

/// Direction of an engine pin, seen from the MCU.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PinDirection {
    /// The MCU drives the pin; edges are reported to the kernel.
    Output,
    /// The kernel drives the pin into the MCU (`SET_STATE`).
    Input,
    /// An ADC input (ADR-003 D6): the kernel pushes `Analog` values, which
    /// the engine writes to Breadboard's ADC model as timed inputs (whole
    /// microvolts from their lattice points; ADR-005 D5, ADR-008 D7). For
    /// such a pin [`PinSpec::gpio`] names the ADC peripheral (e.g. `bbAdc`)
    /// and [`PinSpec::index`] is the channel.
    Adc,
    /// The `#smp` toggle of a loading `adc_in` (ADR-008 D7): an output of
    /// the engine (not a GPIO) that changes level at every acquisition start
    /// of SAADC input [`PinSpec::index`], read from the SAADC's acquisition
    /// ring after each advance. [`PinSpec::gpio`] names the SAADC. Its
    /// presence marks the input as loaded, which arms the TACQ >= 2 L
    /// refusal.
    AdcSample,
    /// The `#oe` output of an nRF52840 GPIO (ADR-009 D5, milestone P2): an
    /// output of the engine (not a GPIO event) at the level of the pin's
    /// `PIN_CNF.DIR` (1 = output), from the `PIN_CNF` write hook on its
    /// port's DIR/DIRSET/DIRCLR and `PIN_CNF` registers, each change at the
    /// write's own virtual time by the lattice rule of GPIO events. Low after
    /// reset (`PIN_CNF` = 0x2, an input). [`PinSpec::gpio`] and
    /// [`PinSpec::index`] name the GPIO pin.
    OutputEnable,
    /// A CPU state output of the nRF52840 (ADR-009 D4, milestone P3):
    /// `#run`, `#hfxo`, `#nvmc` or `#saadc`, an output of the engine (not a
    /// GPIO) from the state block's ring, each change at its exact virtual
    /// time by the lattice rule of GPIO events. [`PinSpec::index`] is the
    /// state's number in [`NRF_STATES`]. `#run` is high after reset, the
    /// others low.
    State,
}

/// One MCU pin exposed to the kernel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinSpec {
    /// Pin name on the engine side, e.g. `PA5`.
    pub name: String,
    /// Renode GPIO controller name, e.g. `gpioPortA` (an ADC input: the ADC
    /// peripheral's name).
    pub gpio: String,
    /// Pin index within the controller (an ADC input: the channel).
    pub index: i32,
    pub direction: PinDirection,
}

impl PinSpec {
    /// STM32 style pin: `stm32("PA5", Output)` -> `gpioPortA` pin 5.
    pub fn stm32(name: &str, direction: PinDirection) -> Result<PinSpec, EngineError> {
        let bad = || EngineError::Other(format!("not an STM32 pin name: {name:?}"));
        let rest = name.strip_prefix('P').ok_or_else(bad)?;
        let mut chars = rest.chars();
        let port = chars
            .next()
            .filter(|c| c.is_ascii_uppercase())
            .ok_or_else(bad)?;
        let index: i32 = chars.as_str().parse().map_err(|_| bad())?;
        if !(0..16).contains(&index) {
            return Err(bad());
        }
        Ok(PinSpec {
            name: name.to_string(),
            gpio: format!("gpioPort{port}"),
            index,
            direction,
        })
    }

    /// nRF52840 pin (ADR-008 D2): `nrf("P0.13", Output)` -> `gpio0` pin 13.
    /// `P<port>.<nn>` with P0.00-P0.31 and P1.00-P1.15 (the QIAA package has
    /// 16 P1 pins; Renode models 32, the rest are refused). The pin number
    /// is one or two decimal digits (`P0.6` and `P0.06` are the same pin, and
    /// the name is kept as written).
    pub fn nrf(name: &str, direction: PinDirection) -> Result<PinSpec, EngineError> {
        let (port, index) = nrf_pin(name).ok_or_else(|| {
            EngineError::Other(format!(
                "not an nRF52840 pin name: {name:?} (expected P0.00-P0.31 or P1.00-P1.15)"
            ))
        })?;
        Ok(PinSpec {
            name: name.to_string(),
            gpio: format!("gpio{port}"),
            index: index as i32,
            direction,
        })
    }

    /// An ADC input: pin `name` (e.g. `PA1`) read by channel `channel` of
    /// the ADC peripheral `adc` (e.g. `adc` on `stm32f072.repl`).
    pub fn adc(name: &str, adc: &str, channel: i32) -> PinSpec {
        PinSpec {
            name: name.to_string(),
            gpio: adc.to_string(),
            index: channel,
            direction: PinDirection::Adc,
        }
    }

    /// The `#smp` toggle output of a loading `adc_in` on input `input` of the
    /// SAADC `adc` (ADR-008 D7), e.g. `P0.02#smp`.
    pub fn adc_sample(name: &str, adc: &str, input: i32) -> PinSpec {
        PinSpec {
            name: name.to_string(),
            gpio: adc.to_string(),
            index: input,
            direction: PinDirection::AdcSample,
        }
    }

    /// A CPU state output of the nRF52840 (`#run`, `#hfxo`, `#nvmc`,
    /// `#saadc`; ADR-009 D4).
    pub fn nrf_state(name: &str) -> Result<PinSpec, EngineError> {
        let index = name
            .strip_prefix('#')
            .and_then(|s| NRF_STATES.iter().position(|x| *x == s))
            .ok_or_else(|| {
                EngineError::Other(format!(
                    "{name:?}: not a CPU state output of the nRF52840 (expected one of {})",
                    NRF_STATES
                        .iter()
                        .map(|s| format!("#{s}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })?;
        Ok(PinSpec {
            name: name.to_string(),
            gpio: "bbState".into(),
            index: index as i32,
            direction: PinDirection::State,
        })
    }

    /// The `#pofwarn` input of the nRF52840's POWER model (ADR-009 D6,
    /// Phase 2 P4): the power-fail comparator's output, a watched digital
    /// input (an interrupt source like EXTI, not a sampled input) on the
    /// `clock` peripheral (`BbNrf52Power`), GPIO input 0.
    pub fn nrf_pofwarn() -> PinSpec {
        PinSpec {
            name: NRF_POFWARN.into(),
            gpio: "clock".into(),
            index: 0,
            direction: PinDirection::Input,
        }
    }

    /// The `#bor` input of the nRF52840's POWER model (ADR-009 D7, Phase 2
    /// P5): the brown-out comparator's output, a watched digital input. It is
    /// no GPIO: a rise holds the machine in reset at its lattice point (a
    /// machine reset, the CPU halted), a fall resets it again and releases
    /// it, through `BbNrf52Power`'s brown-out control on `clock`.
    pub fn nrf_bor() -> PinSpec {
        PinSpec {
            name: NRF_BOR.into(),
            gpio: "clock".into(),
            index: -1,
            direction: PinDirection::Input,
        }
    }

    /// The `#oe` output of nRF52840 GPIO `name` (`P0.06#oe`: the pin's
    /// `PIN_CNF.DIR`, ADR-009 D5).
    pub fn nrf_oe(name: &str) -> Result<PinSpec, EngineError> {
        let pin = name.strip_suffix("#oe").ok_or_else(|| {
            EngineError::Other(format!("{name:?}: an output-enable pin is <pin>#oe"))
        })?;
        let mut p = PinSpec::nrf(pin, PinDirection::OutputEnable)?;
        p.name = name.to_string();
        Ok(p)
    }
}

/// `(port, pin)` of an nRF52840 pin name `P<port>.<n>` (ADR-008 D2):
/// P0.00-P0.31, P1.00-P1.15; `None` otherwise.
pub fn nrf_pin(name: &str) -> Option<(u32, u32)> {
    let (port, n) = name.strip_prefix('P')?.split_once('.')?;
    if n.is_empty() || n.len() > 2 || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u32 = n.parse().ok()?;
    match port {
        "0" if n < 32 => Some((0, n)),
        "1" if n < 16 => Some((1, n)),
        _ => None,
    }
}

/// nRF52840 GPIO drive configuration, `PIN_CNF.DRIVE` (bits 8-10; nRF52840
/// PS v1.1 §6.9.2.10). Renode stores it and ignores it, so the pin model's
/// parameter set carries the electrical behaviour and the end-of-run audit
/// reports a mismatch (ADR-008 D4).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NrfDrive {
    S0S1,
    H0S1,
    S0H1,
    H0H1,
    D0S1,
    D0H1,
    S0D1,
    H0D1,
}

impl NrfDrive {
    const ALL: [NrfDrive; 8] = [
        NrfDrive::S0S1,
        NrfDrive::H0S1,
        NrfDrive::S0H1,
        NrfDrive::H0H1,
        NrfDrive::D0S1,
        NrfDrive::D0H1,
        NrfDrive::S0D1,
        NrfDrive::H0D1,
    ];

    /// The drive of a `PIN_CNF` value.
    pub fn of_pin_cnf(cnf: u32) -> NrfDrive {
        NrfDrive::ALL[((cnf >> 8) & 7) as usize]
    }

    /// One side disconnected (`D0`/`D1`): open drain or open source.
    pub fn is_open(self) -> bool {
        matches!(
            self,
            NrfDrive::D0S1 | NrfDrive::D0H1 | NrfDrive::S0D1 | NrfDrive::H0D1
        )
    }
}

impl std::fmt::Display for NrfDrive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

impl std::str::FromStr for NrfDrive {
    type Err = String;
    fn from_str(s: &str) -> Result<NrfDrive, String> {
        NrfDrive::ALL
            .into_iter()
            .find(|d| d.to_string() == s)
            .ok_or_else(|| {
                format!(
                    "{s:?}: not an nRF52840 drive (S0S1, H0S1, S0H1, H0H1, D0S1, D0H1, S0D1, H0D1)"
                )
            })
    }
}

/// What the board expects of one nRF52840 pin's `PIN_CNF` (ADR-008 D4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinCnfExpect {
    /// Bound as `digital_out`, with the drive of its parameter set if the
    /// binding names one.
    DigitalOut { drive: Option<NrfDrive> },
    /// Bound as `digital_in`.
    DigitalIn,
    /// Not bound, but its net is in the analog scope: it must not be an
    /// output, because its net gets no glue.
    Unbound,
}

/// One pin of the end-of-run `PIN_CNF` audit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinCnfAudit {
    /// nRF pin name, e.g. `P0.13`.
    pub pin: String,
    pub expect: PinCnfExpect,
}

/// A disagreement the `PIN_CNF` audit found, for a `log` record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinCnfFinding {
    pub pin: String,
    /// The `PIN_CNF` value read.
    pub cnf: u32,
    /// `warn`, or `error` for an open-drain or open-source output bound as
    /// `digital_out`.
    pub level: bbcore::event::LogLevel,
    pub msg: String,
}

/// The audit of one pin: `None` when `cnf` agrees with `expect` (ADR-008
/// D4: DIR against the bound model, DRIVE against the bound set, an
/// unbound pin configured as an output; open drain against `digital_out`
/// is an error).
pub fn pin_cnf_check(engine: &str, a: &PinCnfAudit, cnf: u32) -> Option<PinCnfFinding> {
    use bbcore::event::LogLevel;
    let output = cnf & 1 != 0;
    let drive = NrfDrive::of_pin_cnf(cnf);
    let n = nrf_pin(&a.pin).map(|(_, n)| n).unwrap_or(0);
    let what = format!(
        "PIN_CNF[{n}] = {cnf:#010x} ({}, drive {drive})",
        if output { "output" } else { "input" }
    );
    let pin = format!("{engine}.{}", a.pin);
    let (level, msg) = match &a.expect {
        PinCnfExpect::DigitalOut { .. } if !output => (
            LogLevel::Warn,
            format!("{pin} is bound as digital_out but the firmware left it an input: {what}"),
        ),
        PinCnfExpect::DigitalOut { .. } if drive.is_open() => (
            LogLevel::Error,
            format!(
                "{pin} is bound as digital_out (push-pull) but the firmware configured an open \
                 drive: {what}"
            ),
        ),
        PinCnfExpect::DigitalOut { drive: Some(want) } if *want != drive => (
            LogLevel::Warn,
            format!("{pin} is bound with drive {want} but the firmware configured {what}"),
        ),
        PinCnfExpect::DigitalIn if output => (
            LogLevel::Warn,
            format!(
                "{pin} is bound as digital_in but the firmware configured it as an output: {what}"
            ),
        ),
        PinCnfExpect::Unbound if output => (
            LogLevel::Warn,
            format!(
                "{pin} is not bound, but the firmware configured it as an output and its net is \
                 in the analog scope (it gets no glue, so nothing drives it): {what}"
            ),
        ),
        _ => return None,
    };
    Some(PinCnfFinding {
        pin: a.pin.clone(),
        cnf,
        level,
        msg: format!("PIN_CNF audit: {msg}"),
    })
}

/// How often the engine cross-checks Renode's virtual time and output pin
/// states against its own tracking (ADR-003 D1.2). The checks are pure reads
/// (`GET_TIME`, `GPIO GET_STATE`): every mode gives byte-identical outputs,
/// and they differ only in cost and in how soon a mismatch is reported.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Verify {
    /// After every advance (the Phase 0 behaviour; one CI job runs it).
    Every,
    /// After an advance whose grant carried a GPIO event or an applied
    /// input, and at the end of the run ([`bbcore::Engine::end_of_run`]).
    #[default]
    Edges,
    /// Only at the end of the run.
    Final,
}

impl std::str::FromStr for Verify {
    type Err = String;
    fn from_str(s: &str) -> Result<Verify, String> {
        match s {
            "every" => Ok(Verify::Every),
            "edges" => Ok(Verify::Edges),
            "final" => Ok(Verify::Final),
            _ => Err(format!("{s:?}: expected every, edges or final")),
        }
    }
}

/// A deliberately injected engine fault, for testing that [`Verify`]
/// catches a desynchronised engine. Never used outside tests.
#[doc(hidden)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The first `RUN_FOR` of an advance to a grant `>= at` runs `ns`
    /// nanoseconds longer than the engine tracks (a time mismatch).
    RunForExtraNs { at: Time, ns: u64 },
    /// The first GPIO event stamped at or after `at` ns is discarded, so the
    /// tracked pin level goes stale (a GPIO mismatch).
    DropGpioEvent { at_ns: u64 },
    /// The next quiet promise is `ns` nanoseconds longer than the block
    /// says (an over-long promise: the wake audit must catch it).
    StretchPromise { ns: u64 },
    /// The next brown-out's read-back of the POWER model's control register
    /// disagrees with the hold or release the engine wrote (a reset that
    /// failed, ADR-009 D7): the engine fails, and a pool must not reuse the
    /// process (ADR-009 Amendment 12, decision D-close 7).
    BorReadback,
    /// The held drive's own negative control (ADR-003 Amendment 13,
    /// "Fences and rules"): the `nth` hold answer of the run (1-based,
    /// counting the t = 0 hold) is sent wrongly, as `kind` says. Renode
    /// releases the hold all the same and logs the answer, so the
    /// `renode.log` check must flag the run. The only fault the held drive
    /// accepts ([`held_eligible`], clause 4); the `RUN_FOR` drive never
    /// sends a hold answer, so it ignores it.
    BadHoldAck { nth: u64, kind: protocol::BadAck },
}

/// Configuration of a [`RenodeEngine`].
#[derive(Clone, Debug)]
pub struct RenodeConfig {
    /// Engine name (unique within a scheduler).
    pub name: String,
    /// The `renode` launcher. See [`find_renode`].
    pub renode: PathBuf,
    /// Firmware ELF to load with `sysbus LoadELF`.
    pub firmware: PathBuf,
    pub platform: Platform,
    /// Renode machine name.
    pub machine: String,
    pub pins: Vec<PinSpec>,
    /// Renode's global quantum, which is the grant lattice `L` (ADR-003 D2,
    /// `bb run --renode-quantum`). Every `RUN_FOR` ends on a multiple of it.
    /// It is the firmware-timing, edge-stamp and input resolution, and part
    /// of the run configuration: changing it changes results. Must be a
    /// positive whole number of nanoseconds.
    pub quantum: Time,
    /// `emulation SetSeed`.
    pub seed: i32,
    /// When to check Renode's virtual time and the output pin states against
    /// what the engine tracked. Costs round trips; never changes results.
    pub verify: Verify,
    /// How long to wait for Renode to start and open its server (wall clock;
    /// never affects results).
    pub startup_timeout: Duration,
    /// Socket I/O timeout for a single request (wall clock).
    pub io_timeout: Duration,
    /// CPU lookahead (ADR-003 D5): the plugin and `quiet_until`.
    pub lookahead: LookaheadCfg,
    /// Extra monitor lines run after the firmware is loaded and before the
    /// lookahead block is armed (tests: e.g. attach a UART terminal to make
    /// the self-test fail). Never set by `bb`.
    #[doc(hidden)]
    pub extra_monitor: Vec<String>,
    /// A warm Renode pool's socket (ADR-004 Part B): lease a pre-warmed
    /// process from it when one matches and is idle, else start Renode
    /// fresh. Never changes results. Default: [`pool::POOL_ENV`].
    pub pool: Option<PathBuf>,
    /// Messages after which the engine replaces its External Control
    /// connection, between two `RUN_FOR`s while Renode is paused (Renode
    /// 1.17.0 crashes after about 524 000 on one connection, see
    /// [`protocol::EC_MESSAGE_LIMIT`]; ADR-004 Amendment 8). 0: never (a
    /// request then fails at the limit). Never changes results. Default:
    /// [`EC_MESSAGES_ENV`], else [`EC_MESSAGES_DEFAULT`].
    #[doc(hidden)]
    pub ec_messages_per_connection: u64,
    /// The nRF52840 pins the end-of-run `PIN_CNF` audit reads (ADR-008 D4;
    /// [`Platform::Nrf52840Bb`] only). Empty: no audit. The audit reads
    /// after the last grant, so it never changes a result; its findings are
    /// available from [`RenodeEngine::pin_cnf_findings`].
    pub pin_cnf_audit: Vec<PinCnfAudit>,
    /// `adc_in` pins (by [`PinSpec::name`]) on the nRF52840's SAADC whose
    /// samples become `debug` log records at their sample instants
    /// (`trace_samples`, ADR-008 D7). Empty: none.
    pub adc_trace: Vec<String>,
    /// Turn every line the firmware writes to UARTE0/1 into an `info` log
    /// record (ADR-008 D8; [`Platform::Nrf52840Bb`] only).
    pub uart_log: bool,
    /// The regulator the run's `supply_load` view draws its figures for
    /// (ADR-009 Amendment 12, decision D-close 3; [`Platform::Nrf52840Bb`]
    /// only): `Some(true)` DC/DC, `Some(false)` the LDO. At the run's end the
    /// engine reads the POWER model's `DCDCEN` record and fails the run when
    /// the firmware's regulator setting differs (LDO: it never set `DCDCEN`;
    /// DC/DC: `DCDCEN` is 1 at the end). Read after the last grant, so it
    /// changes no result. `None`: no check.
    pub regulator_dcdc: Option<bool>,
    /// Report the PWM models' pin changes (ADR-008 D9, Amendment 9;
    /// [`Platform::Nrf52840Bb`] only): every change of a pin that a PWM
    /// channel drives (`PSEL.OUT[n]` connected, generation running), read
    /// from the host port's pin ring after each advance at its exact time,
    /// and arbitrated with the pin's GPIO level (a released pin is the
    /// GPIO's `OUT` level again). Changes nothing in Renode; without PWM
    /// activity no ring entry exists and nothing is read.
    pub pwm: bool,
    /// GDB passthrough (`bb run --gdb`, ADR-008 D10, Amendment 7): Renode's
    /// GDB stub behind the [`gdb::GdbProxy`] on `127.0.0.1`. Needs lookahead
    /// off; the engine then starts Renode fresh (never from the pool),
    /// without the JIT startup profile, and its External Control reads have
    /// no timeout (a halted CPU holds a `RUN_FOR` open).
    pub gdb: Option<gdb::GdbConfig>,
    /// ADR-017: publish the stop view (with `gdb`) and the grant mirror.
    /// Every constructor sets it to `false`.
    pub inspect: bool,
    /// Called with the listener's port each time the engine is about to
    /// have Renode connect to it ([`EcPhase`]): before Renode is spawned or
    /// the leased process runs the script, and before each reconnect. The
    /// exposure gate (ADR-015 G4) connects a foreign client there first.
    /// Never set by `bb`; never changes results.
    #[doc(hidden)]
    pub ec_hook: Option<EcHook>,
    /// How Renode is advanced (ADR-003 Amendment 13): [`Drive::RunFor`],
    /// the default, or [`Drive::Held`] for a run whose every grant is one
    /// lattice cell ([`held_eligible`]). Never changes results.
    pub drive: Drive,
    /// The run's end, which [`Drive::Held`] needs (its last chunk ends
    /// there; a positive lattice point). The `RUN_FOR` drive ignores it.
    pub run_end: Option<Time>,
    /// Cells per held chunk, K (ADR-003 Amendment 13, "The chunk size K"):
    /// 1 to [`HELD_CHUNK_MAX`]. Default: [`HELD_CHUNK_ENV`], else
    /// [`HELD_CHUNK_DEFAULT`]. Never changes results on a board that meets
    /// the amendment's rule 2, so `run.json` does not record it.
    #[doc(hidden)]
    pub held_chunk_cells: u64,
    /// Engine-test configurations of the held drive, never set by `bb`.
    #[doc(hidden)]
    pub held_test: HeldTest,
    /// Copy `renode.log` into this directory, as `<name>.renode.log`, when
    /// the engine is dropped (the held drive's `renode.log` check, ADR-003
    /// Amendment 13; it replaces the spike's `BB_O0B_KEEP_LOG`). A test
    /// knob: never changes results. Default: [`LOG_COPY_ENV`].
    #[doc(hidden)]
    pub log_copy: Option<PathBuf>,
    /// Renode's emulation mode line in the session (the Renode 1.17.1
    /// trial, [`version`]): by default `SynchronizedTimers` on Renode
    /// 1.17.1 and later, so that a GPIO event is sent from the pin hook as
    /// on 1.17.0, and no line on 1.17.0. Default: [`version::MODE_ENV`].
    #[doc(hidden)]
    pub emulation_mode: version::ModeChoice,
    /// How the engine reaches Renode ([`inproc`], the librenode trial):
    /// [`Transport::Tcp`], which every constructor sets, or
    /// [`Transport::Inproc`] (Renode 1.17.1 or later in this process).
    /// Never changes results. Only `bb run` reads
    /// [`inproc::TRANSPORT_ENV`].
    #[doc(hidden)]
    pub transport: Transport,
}

/// When [`RenodeConfig::ec_hook`] is called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EcPhase {
    /// Before Renode is started (or the leased process runs the script).
    Start,
    /// Before the reconnect with this number (1, 2, ...).
    Reconnect(u64),
}

/// A test hook of [`RenodeConfig::ec_hook`].
#[derive(Clone)]
pub struct EcHook(pub std::sync::Arc<dyn Fn(EcPhase, u16) + Send + Sync>);

impl std::fmt::Debug for EcHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EcHook")
    }
}

/// Environment override of [`RenodeConfig::io_timeout`] in seconds (a test
/// knob: the GDB gate shows that a halt longer than it does not fail).
#[doc(hidden)]
pub const IO_TIMEOUT_ENV: &str = "BB_RENODE_IO_TIMEOUT";

fn io_timeout_from_env() -> Duration {
    std::env::var(IO_TIMEOUT_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|s| *s > 0)
        .map_or(Duration::from_secs(120), Duration::from_secs)
}

/// The default of [`RenodeConfig::ec_messages_per_connection`]: a quarter
/// of Renode 1.17.0's limit, so one grant's messages never reach it.
pub const EC_MESSAGES_DEFAULT: u64 = 100_000;

/// Environment override of [`RenodeConfig::ec_messages_per_connection`]
/// (gates force frequent reconnects with it). A test knob; never changes
/// results.
#[doc(hidden)]
pub const EC_MESSAGES_ENV: &str = "BB_RENODE_EC_MESSAGES";

fn ec_messages_from_env() -> u64 {
    std::env::var(EC_MESSAGES_ENV)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(EC_MESSAGES_DEFAULT)
}

/// How a [`RenodeEngine`] advances Renode (ADR-003 Amendment 13).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Drive {
    /// One blocking `RUN_FOR` per advance (and per input lattice point
    /// inside it): the drive every golden was made with, and the only one
    /// for `--gdb`, brown-out boards, a resumed run and long grants.
    #[default]
    RunFor,
    /// For runs whose every grant is one lattice cell ([`held_eligible`]):
    /// one `RUN_FOR` per chunk of [`RenodeConfig::held_chunk_cells`] cells,
    /// Renode held at every lattice point by External Control's
    /// time-elapsed callback, the exchange done while it is held.
    Held,
}

impl Drive {
    /// The drive's name in `bb run --renode-drive` and `run.json`.
    pub fn as_str(self) -> &'static str {
        match self {
            Drive::RunFor => "run-for",
            Drive::Held => "held",
        }
    }
}

impl std::fmt::Display for Drive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The default of [`RenodeConfig::held_chunk_cells`]: 1000 cells per held
/// `RUN_FOR` (ADR-003 Amendment 13, "The chunk size K").
pub const HELD_CHUNK_DEFAULT: u64 = 1000;

/// The largest K: with at most 30 messages per cell a chunk stays below
/// [`protocol::EC_MESSAGE_LIMIT`] past the reconnect threshold. A chunk of
/// the whole run is not offered: reconnects happen only at chunk starts.
pub const HELD_CHUNK_MAX: u64 = 10_000;

/// Environment override of [`RenodeConfig::held_chunk_cells`] (a test
/// knob in the pattern of [`EC_MESSAGES_ENV`]; a value that is not a whole
/// number reads as 0, which the engine refuses).
#[doc(hidden)]
pub const HELD_CHUNK_ENV: &str = "BB_RENODE_HELD_CHUNK";

fn held_chunk_from_env() -> u64 {
    match std::env::var(HELD_CHUNK_ENV) {
        Ok(v) => v.trim().parse().unwrap_or(0),
        Err(_) => HELD_CHUNK_DEFAULT,
    }
}

/// Environment default of [`RenodeConfig::log_copy`]: a directory that
/// receives a copy of each engine's `renode.log` (a test knob of the held
/// drive's `renode.log` check, ADR-003 Amendment 13).
#[doc(hidden)]
pub const LOG_COPY_ENV: &str = "BB_RENODE_LOG_COPY";

fn log_copy_from_env() -> Option<PathBuf> {
    std::env::var_os(LOG_COPY_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Engine-test configurations of the held drive (ADR-003 Amendment 13);
/// `bb run` cannot reach them.
#[doc(hidden)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct HeldTest {
    /// The spike's bisect rung "noop": every hold answered at once and one
    /// cell per `RUN_FOR`, which each advance waits for (the callback
    /// registered, nothing done inside it). For diagnosis.
    pub noop: bool,
    /// The reset fence off (rule 3's negative control): a machine reset bb
    /// did not make is counted but does not fail the run.
    pub no_reset_fence: bool,
}

/// The held drive's counters ([`RenodeEngine::held_stats`]; the same
/// figures as its stderr summary line).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct HeldStats {
    /// K, cells per chunk.
    pub chunk_cells: u64,
    /// Holds at a granted lattice point (one per advance).
    pub holds: u64,
    /// `RUN_FOR`s sent (chunks).
    pub chunks: u64,
    /// Time-elapsed callback registrations (one per connection).
    pub registrations: u64,
    /// The zero-length sync phase's hold at t = 0 (exactly one per run on
    /// a fresh time source).
    pub stray: u64,
    /// External Control connections replaced.
    pub reconnects: u64,
    /// Machine resets that bb did not make, seen by the reset fence's hook.
    pub resets: u64,
}

/// What decides whether every grant of a run is one lattice cell: the
/// kernel's configuration (`bbcore::SchedulerConfig`) and its plan
/// (ADR-003 Amendment 13, "Selection", clause 1).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GrantFacts {
    /// The grant lattice `L` (`--renode-quantum`).
    pub lattice: Time,
    /// The kernel's grant cap (`SchedulerConfig::max_quantum`).
    pub max_quantum: Time,
    /// The plan is cyclic (a feedback loop): the kernel then caps every
    /// grant at its loop quantum unless a quiet promise lifts the cap.
    pub cyclic: bool,
    /// The kernel's own lookahead flag (`SchedulerConfig::lookahead`), not
    /// the plugin's: with it on, a cyclic plan may take long grants from
    /// any engine's promise, a device's among them (ADR-014).
    pub lookahead: bool,
    /// The kernel's loop cap (`SchedulerConfig::loop_quantum`; `None` is
    /// one lattice cell).
    pub loop_quantum: Option<Time>,
}

impl GrantFacts {
    /// Every grant is capped at one lattice cell by the kernel's own
    /// configuration: `max_quantum == L`, or a cyclic plan with the
    /// kernel's lookahead off and a loop quantum of one cell.
    pub fn one_cell(&self) -> bool {
        self.max_quantum == self.lattice
            || (self.cyclic
                && !self.lookahead
                && self.loop_quantum.unwrap_or(self.lattice) == self.lattice)
    }
}

/// The facts of a run that decide whether it may run in [`Drive::Held`]
/// ([`held_eligible`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct HeldFacts {
    /// Clause 1. `None` where the kernel's configuration is unknown (the
    /// engine at its start, [`RenodeConfig::held_facts`]); the engine then
    /// checks every advance instead (one cell, else a protocol error).
    pub grants: Option<GrantFacts>,
    /// Clause 2: `--gdb` (ADR-008 D10).
    pub gdb: bool,
    /// Clause 3: a brown-out input ([`NRF_BOR`]) among the Renode pins.
    pub brown_out: bool,
    /// Clause 4: an injected [`Fault`] other than [`Fault::BadHoldAck`].
    pub fault: bool,
}

/// Why a run may not use [`Drive::Held`] ([`held_eligible`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum HeldRefusal {
    /// A grant may be longer than one lattice cell.
    NotOneCell,
    /// `--gdb`: the GDB proxy forwards a resume only inside a running
    /// `RUN_FOR` and switches the step mode between two of them, which a
    /// held chunk does not have (ADR-008 D10, Amendments 7 and 8).
    Gdb,
    /// A brown-out input (`#bor`): its reset must run at the lattice point
    /// after every action due there, with the machine paused, which a hold
    /// cannot give (ADR-009 D7).
    BrownOut,
    /// An injected engine fault: a test device of the `RUN_FOR` drive.
    Fault,
}

impl HeldRefusal {
    /// What to do instead.
    pub fn remedy(self) -> &'static str {
        match self {
            HeldRefusal::NotOneCell => {
                "run the one-cell reference (--max-quantum equal to --renode-quantum, or a \
                 feedback board with --lookahead off), or use --renode-drive run-for"
            }
            HeldRefusal::Gdb | HeldRefusal::BrownOut | HeldRefusal::Fault => {
                "use --renode-drive run-for (or auto, which picks it)"
            }
        }
    }
}

impl std::fmt::Display for HeldRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            HeldRefusal::NotOneCell => "a grant may be longer than one lattice cell",
            HeldRefusal::Gdb => "--gdb keeps the run-for drive (ADR-008 D10)",
            HeldRefusal::BrownOut => {
                "a brown-out input (#bor) is bound, and a brown-out keeps the run-for drive"
            }
            HeldRefusal::Fault => "an injected engine fault is armed",
        })
    }
}

/// The held drive's eligibility predicate (ADR-003 Amendment 13,
/// "Selection"): `Ok` when a run with these facts may run in
/// [`Drive::Held`], else the first reason it may not, in clause order (one
/// cell, `--gdb`, a brown-out input, a fault). Pure: the CLI uses it to
/// choose a drive (and to refuse `--renode-drive held`) before any engine
/// starts, and [`RenodeEngine::start`] to refuse a configuration.
pub fn held_eligible(facts: &HeldFacts) -> Result<(), HeldRefusal> {
    if facts.grants.is_some_and(|g| !g.one_cell()) {
        return Err(HeldRefusal::NotOneCell);
    }
    if facts.gdb {
        return Err(HeldRefusal::Gdb);
    }
    if facts.brown_out {
        return Err(HeldRefusal::BrownOut);
    }
    if facts.fault {
        return Err(HeldRefusal::Fault);
    }
    Ok(())
}

/// The callback id the held drive registers (any 4-byte value; Renode
/// echoes it in every hold).
const HOLD_ID: i32 = 0x0B0B;

/// The reset fence's record in the workdir: `armed`, then one line per
/// machine reset with its virtual time in ns (ADR-003 Amendment 13, rule 3).
const RESET_LOG: &str = "machine_resets.log";

/// The reset fence's hook (ADR-003 Amendment 13, rule 3), run from the
/// held drive's session script only. Every machine reset raises
/// `Machine.MachineReset` (Renode 1.17.0 `Machine.cs`, `Reset`); the hook
/// appends its virtual time to a file in the workdir, which the engine
/// reads at every chunk start and at the run's end. It reads the time
/// source and writes a file: no emulation state, no platform `.repl` and
/// no plugin source.
const RESET_HOOK_PY: &str = "\
def bb_reset_hook(machine, path):
    f = open(path, 'w')
    f.write('armed\\n')
    f.close()
    def on_reset(m):
        f = open(path, 'a')
        f.write('%d\\n' % m.LocalTimeSource.ElapsedVirtualTime.TotalNanoseconds)
        f.close()
    machine.MachineReset += on_reset
";

impl RenodeConfig {
    /// STM32F103 with PA5 as an output and a 10 us quantum (lattice): the
    /// Phase 0 spike setup.
    pub fn stm32f103(renode: PathBuf, firmware: PathBuf) -> RenodeConfig {
        RenodeConfig {
            name: ENGINE_NAME.to_string(),
            renode,
            firmware,
            platform: Platform::Stm32f103Offline,
            machine: "bb".to_string(),
            pins: vec![PinSpec::stm32("PA5", PinDirection::Output).expect("valid pin")],
            quantum: Time::from_us(10),
            seed: 0,
            verify: Verify::Edges,
            startup_timeout: Duration::from_secs(120),
            io_timeout: io_timeout_from_env(),
            lookahead: LookaheadCfg::default(),
            extra_monitor: Vec::new(),
            pool: pool::from_env(),
            ec_messages_per_connection: ec_messages_from_env(),
            pin_cnf_audit: Vec::new(),
            adc_trace: Vec::new(),
            uart_log: false,
            regulator_dcdc: None,
            pwm: false,
            gdb: None,
            inspect: false,
            ec_hook: None,
            drive: Drive::RunFor,
            run_end: None,
            held_chunk_cells: held_chunk_from_env(),
            held_test: HeldTest::default(),
            log_copy: log_copy_from_env(),
            emulation_mode: version::ModeChoice::from_env(),
            transport: Transport::Tcp,
        }
    }

    /// Breadboard's nRF52840 (`nrf52840-bb@4`, ADR-008 D1) with P0.13 as an
    /// output and a 10 us quantum.
    pub fn nrf52840(renode: PathBuf, firmware: PathBuf) -> RenodeConfig {
        RenodeConfig {
            platform: Platform::Nrf52840Bb,
            pins: vec![PinSpec::nrf("P0.13", PinDirection::Output).expect("valid pin")],
            ..RenodeConfig::stm32f103(renode, firmware)
        }
    }

    /// The held drive's checks of its own configuration, which need no
    /// engine (ADR-003 Amendment 13): the run's end a positive lattice
    /// point, and K ([`RenodeConfig::held_chunk_cells`]) 1 to
    /// [`HELD_CHUNK_MAX`]. The CLI runs them before any output is written,
    /// for a run it drives held (an invalid test knob is then refused, also
    /// under `auto`, instead of failing at the engine's start after the
    /// output directory exists); [`RenodeEngine::start`] runs them again.
    /// Returns the run's end.
    pub fn held_run_check(&self) -> Result<Time, String> {
        let end = self
            .run_end
            .ok_or_else(|| "it needs the run's end (RenodeConfig::run_end)".to_string())?;
        if end.is_zero() || !end.as_fs().is_multiple_of(self.quantum.as_fs()) {
            return Err(format!(
                "the run's end {end} is not a positive multiple of the lattice {}",
                self.quantum
            ));
        }
        if !(1..=HELD_CHUNK_MAX).contains(&self.held_chunk_cells) {
            return Err(format!(
                "K = {} cells per chunk, expected 1 to {HELD_CHUNK_MAX} ({HELD_CHUNK_ENV}, a test \
                 knob, sets it; a value that is not a whole number reads as 0)",
                self.held_chunk_cells
            ));
        }
        Ok(end)
    }

    /// The facts of [`held_eligible`] this configuration knows: `--gdb` and
    /// a brown-out input; no fault is armed before the engine starts.
    /// `grants` is the kernel's side (clause 1), `None` where it is
    /// unknown.
    pub fn held_facts(&self, grants: Option<GrantFacts>) -> HeldFacts {
        HeldFacts {
            grants,
            gdb: self.gdb.is_some(),
            brown_out: self.pins.iter().any(|p| p.name == NRF_BOR),
            fault: false,
        }
    }
}

/// Where the compiled plugin assembly for `renode` is cached (ADR-003
/// Amendment 8, ADR-005 D6): `<cache_dir>/bb_plugins-<key>.dll`, the key a
/// hash of every source in [`PLUGIN_SOURCES`] and the canonical Renode
/// launcher.
pub fn plugin_cache_path(renode: &Path, cache_dir: Option<&Path>) -> Result<PathBuf, EngineError> {
    let cache_dir = cache_dir
        .map(Path::to_path_buf)
        .or_else(default_cache_dir)
        .ok_or_else(|| {
            EngineError::Other(
                "no cache directory for the Renode plugins (set BB_CACHE_DIR or HOME)".into(),
            )
        })?;
    let renode_id = pool::canonical_renode(renode);
    let mut parts: Vec<&[u8]> = Vec::new();
    for (name, src) in PLUGIN_SOURCES {
        parts.push(name.as_bytes());
        parts.push(src.as_bytes());
    }
    let id = renode_id.to_string_lossy();
    parts.push(id.as_bytes());
    let key = fnv1a64(&parts);
    Ok(cache_dir.join(format!("bb_plugins-{key:016x}.dll")))
}

/// Name of the plugin loader the engine and the pool write into their work
/// directory.
pub(crate) const PLUGIN_LOADER: &str = "bb_plugins_load.py";

/// Name of the loader's error file in the work directory.
pub(crate) const PLUGIN_ERR: &str = "bb_plugins.err";

/// Write the plugin sources and their loader into `dir`; returns the
/// loader (a Python file the monitor `include`s).
pub fn write_plugin_loader(dir: &Path, cache: &Path, err: &Path) -> Result<PathBuf, EngineError> {
    write_plugin_loader_for(dir, cache, err, false)
}

/// [`write_plugin_loader`], with the in-process loader text
/// ([`plugin_loader_inproc_py`]) when `in_process`.
fn write_plugin_loader_for(
    dir: &Path,
    cache: &Path,
    err: &Path,
    in_process: bool,
) -> Result<PathBuf, EngineError> {
    let mut srcs = Vec::new();
    for (name, src) in PLUGIN_SOURCES {
        let p = dir.join(name);
        std::fs::write(&p, src)?;
        srcs.push(monitor_path(&p)?);
    }
    let loader = dir.join(PLUGIN_LOADER);
    let (cache, err) = (monitor_path(cache)?, monitor_path(err)?);
    let text = if in_process {
        plugin_loader_inproc_py(&srcs, &cache, &err)
    } else {
        plugin_loader_py(&srcs, &cache, &err)
    };
    std::fs::write(&loader, text)?;
    Ok(loader)
}

/// Where the engine's Renode came from.
enum Host {
    /// Spawned by this engine; killed on drop.
    Child(Child),
    /// A process leased from a warm pool (ADR-004 Part B); handed back on
    /// drop.
    Lease(pool::Lease),
    /// Renode in this process through librenode ([`inproc`], the trial).
    InProc(inproc::Host),
}

impl Host {
    /// Startup failed: kill the child, or discard the leased process; in
    /// process, quit Renode when it is idle, else leave it stopped.
    /// Returns whether the workdir must be kept (in process, Renode's host
    /// thread may still read it).
    fn abort(self) -> bool {
        match self {
            Host::Child(mut c) => {
                let _ = c.kill();
                let _ = c.wait();
                false
            }
            Host::Lease(mut l) => {
                let _ = l.end(false);
                false
            }
            Host::InProc(h) => h.abort(),
        }
    }

    /// The Renode process: bb's own in process.
    fn pid(&self) -> u32 {
        match self {
            Host::Child(c) => c.id(),
            Host::Lease(l) => l.pid(),
            Host::InProc(_) => std::process::id(),
        }
    }

    /// A note for error messages: the child's exit status, or the pool.
    fn status_note(&mut self) -> String {
        match self {
            Host::Child(c) => match c.try_wait() {
                Ok(Some(status)) => format!("renode exited ({status}); "),
                _ => String::new(),
            },
            Host::Lease(l) => format!("pooled renode pid {}; ", l.pid()),
            Host::InProc(h) => match h.broken() {
                Some(b) => format!("in-process Renode, transport broken ({b}); "),
                None => "in-process Renode; ".to_string(),
            },
        }
    }
}

/// Default plugin cache directory (see [`LookaheadCfg::cache_dir`]).
fn default_cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("BB_CACHE_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CACHE_HOME").map(|d| PathBuf::from(d).join("bb")))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/bb")))?;
    Some(base.join("renode-plugins"))
}

/// 64-bit FNV-1a, for the plugin cache key (not a security boundary: the
/// cache holds what this engine compiled with the same Renode).
fn fnv1a64(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in p.iter().chain(std::iter::once(&0xFFu8)) {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

/// Python run from the generated script: load the cached plugin assembly,
/// or compile `srcs` (together, into one assembly) with Renode's compiler,
/// load it and cache it. Any failure writes `err` and exits Renode (a
/// failed monitor command would leave it waiting without a server until the
/// startup timeout).
fn plugin_loader_py(srcs: &[String], cache: &str, err: &str) -> String {
    let list = srcs
        .iter()
        .map(|s| format!("r\"{s}\""))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        r#"# Generated by bb-cpu-renode: load Breadboard's Renode plugins (ADR-003 D5, ADR-005 D6).
import System
from Antmicro.Renode.Utilities import TypeManager, AdHocCompiler
BB_SRCS = [{list}]
BB_CACHE = r"{cache}"
BB_ERR = r"{err}"
def bb_fail(msg):
    f = open(BB_ERR, "w")
    f.write(msg)
    f.close()
    System.Environment.Exit(3)
def bb_load_cached():
    try:
        return System.IO.File.Exists(BB_CACHE) and TypeManager.Instance.ScanFile(BB_CACHE)
    except Exception as e:
        return False
try:
    if not bb_load_cached():
        dll = AdHocCompiler().Compile(System.Array[System.String](BB_SRCS))
        System.Reflection.Assembly.LoadFrom(dll)
        if not TypeManager.Instance.ScanFile(dll):
            bb_fail("TypeManager.ScanFile(" + dll + ") failed")
        try:
            System.IO.Directory.CreateDirectory(System.IO.Path.GetDirectoryName(BB_CACHE))
            tmp = BB_CACHE + "." + str(System.Environment.ProcessId) + ".tmp"
            System.IO.File.Copy(dll, tmp, True)
            System.IO.File.Move(tmp, BB_CACHE, True)
        except Exception as e:
            f = open(BB_ERR + ".cache", "w")
            f.write("caching the compiled plugins failed: " + str(e))
            f.close()
except Exception as e:
    bb_fail("loading the Breadboard plugins failed: " + str(e))
"#
    )
}

/// [`plugin_loader_py`] for Renode in this process ([`inproc`]): a
/// failure writes `err` and raises instead of exiting the process (which
/// is bb's), so the session's `include` fails and the engine reports it.
/// A failure of the inner steps is re-raised past the outer handler, so
/// `err` keeps the first message, as the child's exit does.
fn plugin_loader_inproc_py(srcs: &[String], cache: &str, err: &str) -> String {
    plugin_loader_py(srcs, cache, err)
        .replacen(
            "def bb_fail(msg):\n",
            "class BbFail(Exception):\n    pass\ndef bb_fail(msg):\n",
            1,
        )
        .replacen(
            "    System.Environment.Exit(3)\n",
            "    raise BbFail(msg)\n",
            1,
        )
        .replacen(
            "except Exception as e:\n    bb_fail(\"loading",
            "except BbFail:\n    raise\nexcept Exception as e:\n    bb_fail(\"loading",
            1,
        )
}

/// Environment switch for the ADR-004 G1 baseline: with
/// `BB_RENODE_STOCK_RUNTIME=1` the engine starts Renode with the stock .NET
/// runtime settings, no startup JIT profile (Amendment 6) and the 100 ms
/// connect poll it used before ADR-004 Part A. A measurement knob; it never
/// changes results.
#[doc(hidden)]
pub const STOCK_RUNTIME_ENV: &str = "BB_RENODE_STOCK_RUNTIME";

fn stock_runtime() -> bool {
    std::env::var(STOCK_RUNTIME_ENV).is_ok_and(|v| v == "1")
}

/// How long the engine sleeps between External Control connect attempts
/// (ADR-004 A2: 5 ms; the stock baseline: 100 ms). Wall clock only.
fn connect_poll() -> Duration {
    Duration::from_millis(if stock_runtime() { 100 } else { 5 })
}

/// A [`Command`] for the `renode` launcher with ADR-004 Part A applied and
/// kill-on-parent-death set.
///
/// - `DOTNET_TieredPGO=0` (A1), for this child only: .NET 8's tier-0
///   instrumentation is pure startup cost for Renode, whose hot loop is
///   native tlib code. Codegen tiers never reach results (ADR-004,
///   "Determinism argument" 4). Not set with [`STOCK_RUNTIME_ENV`].
/// - The child gets `SIGKILL` when the thread that spawned it exits
///   (`PR_SET_PDEATHSIG`), so a killed `bb` or pool never leaves a Renode
///   behind (ADR-004 approver decision 7). The spawning thread must
///   therefore live as long as the process is used: `bb`'s main thread, a
///   test's thread, a pool slot's thread.
pub fn renode_command(renode: &Path) -> Command {
    let mut c = Command::new(renode);
    if !stock_runtime() {
        c.env("DOTNET_TieredPGO", "0");
    }
    die_with_parent(&mut c);
    c
}

/// Give `cmd` `PR_SET_PDEATHSIG` = `SIGKILL`: the child dies when the thread
/// that spawns it exits (see [`renode_command`]). `bb test` spawns its
/// `bb run` children with it too.
#[cfg(target_os = "linux")]
pub fn die_with_parent(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    extern "C" {
        fn prctl(option: std::os::raw::c_int, ...) -> std::os::raw::c_int;
        fn getppid() -> std::os::raw::c_int;
    }
    const PR_SET_PDEATHSIG: std::os::raw::c_int = 1;
    const SIGKILL: std::os::raw::c_ulong = 9;
    const ESRCH: i32 = 3;
    let parent = std::process::id() as std::os::raw::c_int;
    // SAFETY: the closure runs in the forked child before exec and only
    // makes two async-signal-safe system calls; it does not allocate.
    unsafe {
        cmd.pre_exec(move || {
            if prctl(PR_SET_PDEATHSIG, SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // The parent may have died between fork and prctl.
            if getppid() != parent {
                return Err(std::io::Error::from_raw_os_error(ESRCH));
            }
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
pub fn die_with_parent(_cmd: &mut Command) {}

/// Environment switch for the startup JIT profile (ADR-004 Amendment 6):
/// `BB_RENODE_JIT_PROFILE=off` starts fresh Renode processes without it.
/// A measurement knob and escape hatch; it never changes results.
#[doc(hidden)]
pub const JIT_PROFILE_ENV: &str = "BB_RENODE_JIT_PROFILE";

/// The .NET multi-core JIT startup profile of a fresh Renode (ADR-004
/// Amendment 6, A3). .NET 8 reads `DOTNET_MultiCoreJitProfile=<name>` at
/// startup: with a profile file `<name><suffix>` present, a background
/// thread JIT-compiles the methods the profile lists while the main thread
/// runs; the runtime appends `<suffix>` (`_clrhost_clrhost_1.prof` for the
/// apphost) and writes a new profile at a graceful shutdown. Only codegen
/// timing changes, never results (ADR-004 "Determinism argument" 4).
///
/// - **Playback** (a profile for this key exists): `MultiCoreJitProfile` =
///   `<dir>/<key>` and `MultiCoreJitNoProfileGather=1`, so the run never
///   writes the cache.
/// - **Gather** (none yet): `MultiCoreJitProfile` = a name unique to this
///   engine; at a clean teardown the engine stops Renode with `SIGTERM`
///   (graceful: the runtime writes the profile, about 0.1 s) instead of
///   `SIGKILL`, then renames the file into place. Parallel first runs each
///   write their own file and the last rename wins; every one is valid.
///
/// The key hashes the canonical Renode launcher, the platform description
/// and whether the lookahead plugin is loaded. A stale or unreadable profile
/// only costs JIT work: the runtime skips what it cannot match.
struct JitProfile {
    dir: PathBuf,
    key: String,
    /// `Some(name)`: gather into `<dir>/<name><suffix>`.
    gather: Option<String>,
}

const JIT_PROFILE_VERSION: &[u8] = b"bb-mcj-1";

/// How long a gathering engine's teardown waits for Renode to have disposed
/// of its External Control client before it sends `SIGTERM`
/// ([`ec::wait_ec_closed`]); a bound, not a delay: the wait ends as soon as
/// the client's threads are gone (a few ms).
const JIT_GATHER_CLOSE_WAIT: Duration = Duration::from_secs(10);

fn jit_profile_dir() -> Option<PathBuf> {
    let base = std::env::var_os("BB_CACHE_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CACHE_HOME").map(|d| PathBuf::from(d).join("bb")))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/bb")))?;
    Some(base.join("renode-jit"))
}

/// The profile file for `key` in `dir`, if one is there (any runtime suffix).
fn jit_profile_file(dir: &Path, key: &str) -> Option<PathBuf> {
    let prefix = format!("{key}_");
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let n = e.file_name().into_string().ok()?;
        (n.starts_with(&prefix) && n.ends_with(".prof")).then(|| e.path())
    })
}

impl JitProfile {
    /// `None` with the stock baseline, `BB_RENODE_JIT_PROFILE=off`, no cache
    /// directory, or an unreadable platform file.
    fn for_run(cfg: &RenodeConfig, instance: u64) -> Option<JitProfile> {
        if stock_runtime() || std::env::var(JIT_PROFILE_ENV).is_ok_and(|v| v == "off") {
            return None;
        }
        let platform = match &cfg.platform {
            Platform::Stm32f103Offline => STM32F103_OFFLINE_REPL.as_bytes().to_vec(),
            Platform::Stm32f072Bb => STM32F072_BB_REPL.as_bytes().to_vec(),
            Platform::Nrf52840Bb => NRF52840_BB_REPL.as_bytes().to_vec(),
            // A path inside the Renode install (e.g. `platforms/cpus/...`)
            // is keyed by its name; the install is in the key already.
            Platform::Repl(p) => std::fs::read(p).unwrap_or_else(|_| p.as_bytes().to_vec()),
        };
        let renode_id = pool::canonical_renode(&cfg.renode);
        let key = format!(
            "renode-{:016x}",
            fnv1a64(&[
                JIT_PROFILE_VERSION,
                renode_id.to_string_lossy().as_bytes(),
                &platform,
                &[u8::from(cfg.lookahead.plugin)],
            ])
        );
        let dir = jit_profile_dir()?;
        std::fs::create_dir_all(&dir).ok()?;
        let gather = jit_profile_file(&dir, &key)
            .is_none()
            .then(|| format!("{key}.tmp-{}-{instance}", std::process::id()));
        Some(JitProfile { dir, key, gather })
    }

    fn apply(&self, cmd: &mut Command) {
        match &self.gather {
            None => {
                cmd.env("DOTNET_MultiCoreJitProfile", self.dir.join(&self.key));
                cmd.env("DOTNET_MultiCoreJitNoProfileGather", "1");
            }
            Some(name) => {
                cmd.env("DOTNET_MultiCoreJitProfile", self.dir.join(name));
                cmd.env_remove("DOTNET_MultiCoreJitNoProfileGather");
            }
        }
    }

    /// After a gathering Renode has exited: move its profile into place.
    /// Best effort; a missing file costs the next run its gather.
    fn publish(&self) {
        let Some(name) = &self.gather else { return };
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for e in rd.flatten() {
            let Ok(n) = e.file_name().into_string() else {
                continue;
            };
            if let Some(suffix) = n.strip_prefix(name.as_str()) {
                let dst = self.dir.join(format!("{}{suffix}", self.key));
                if !suffix.ends_with(".prof") || std::fs::rename(e.path(), &dst).is_err() {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
}

/// Stop a gathering child gracefully (`SIGTERM`, the runtime writes its JIT
/// profile), falling back to `SIGKILL` after `grace`.
fn terminate_gracefully(c: &mut Child, grace: Duration) {
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: std::os::raw::c_int, sig: std::os::raw::c_int) -> std::os::raw::c_int;
        }
        const SIGTERM: std::os::raw::c_int = 15;
        if let Ok(Some(_)) = c.try_wait() {
            return;
        }
        // SAFETY: plain kill(2) on our own, not yet reaped, child.
        if unsafe { kill(c.id() as std::os::raw::c_int, SIGTERM) } == 0 {
            let deadline = Instant::now() + grace;
            while Instant::now() < deadline {
                if let Ok(Some(_)) = c.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
    let _ = grace;
    let _ = c.kill();
    let _ = c.wait();
}

/// Locate the `renode` launcher: `$BB_RENODE`, then `renode` on `PATH`, then
/// `~/.local/bin/renode` (where `make setup` installs it).
pub fn find_renode() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("BB_RENODE") {
        let p = PathBuf::from(p);
        return p.is_file().then_some(p);
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let p = dir.join("renode");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let home = std::env::var_os("HOME")?;
    let p = Path::new(&home).join(".local/bin/renode");
    p.is_file().then_some(p)
}

struct PinState {
    spec: PinSpec,
    gpio: i32,
    /// The level reported to the kernel: the GPIO's, or a PWM channel's
    /// while one drives the pin (ADR-008 Amendment 9).
    level: Level,
    edge_time: Time,
    /// The GPIO's own level, from Renode's GPIO events.
    gpio_level: Level,
    /// A PWM channel drives the pin.
    pwm_owned: bool,
    /// Input pin: the last level driven or queued to be driven.
    scheduled: Option<Level>,
    /// Input pin: the last level driven (`SET_STATE`), which a brown-out
    /// reset drives again (ADR-009 D7).
    applied: Option<Level>,
    /// ADC input: the last value (µV) set or queued to be set.
    scheduled_uv: Option<u32>,
    /// ADC input: the last value (µV) set (for the cross-check).
    applied_uv: Option<u32>,
    /// ADC input on Breadboard's model: pushes are timed inputs through the
    /// host port (a sampled input, ADR-005 D3), not `SetValue` splits.
    timed: bool,
}

/// What an input transition drives.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum InputValue {
    Level(Level),
}

/// An input transition waiting for its lattice point `ceil_L(t)`.
struct PendingInput {
    at_ns: u64,
    pin: usize,
    value: InputValue,
}

/// The SAADC host-port masks of a configuration (ADR-008 D7): `(loaded,
/// traced)` input bits, or `None` when it has neither (nothing to poll).
fn saadc_masks(cfg: &RenodeConfig) -> Option<(u32, u32)> {
    let bit = |i: i32| {
        u32::try_from(i)
            .ok()
            .filter(|i| *i < 32)
            .map_or(0, |i| 1u32 << i)
    };
    let loaded = cfg
        .pins
        .iter()
        .filter(|p| p.direction == PinDirection::AdcSample)
        .fold(0, |m, p| m | bit(p.index));
    let trace = cfg
        .pins
        .iter()
        .filter(|p| p.direction == PinDirection::Adc && cfg.adc_trace.contains(&p.name))
        .fold(0, |m, p| m | bit(p.index));
    (loaded | trace != 0).then_some((loaded, trace))
}

/// What the engine reads from the SAADC's host port after each advance
/// (ADR-008 D7).
struct SaadcPoll {
    loaded: u32,
    trace: u32,
    /// Ring entries consumed so far (acquisitions, samples).
    acq_seen: u32,
    smp_seen: u32,
    /// `#smp` toggles stamped after the last grant end (at a lattice point
    /// that ends a grant: lattice rule 3), `(t, pin)`.
    carried: Vec<(Time, usize)>,
}

/// One change of an output pin's drivers within an advance (ADR-008
/// Amendment 9): the GPIO's level, or a PWM channel connecting with a
/// level, changing it, or releasing the pin.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum PinChange {
    Gpio(Level),
    PwmConnect(Level),
    PwmLevel(Level),
    PwmRelease,
}

/// What the engine reads from the PWM host port's pin ring after each
/// advance (ADR-008 Amendment 9).
struct PwmPoll {
    /// Ring entries consumed (and acknowledged), the low 32 bits.
    seen: u32,
    /// `(PSEL pin = port << 5 | pin, engine pin index)` of every output.
    sel: Vec<(u32, usize)>,
    /// Changes stamped after the last grant end, `(t, pin, change)`.
    carried: Vec<(Time, usize, PinChange)>,
    /// Entries for pins no binding names (reported once on stderr).
    unbound: u64,
}

/// What the engine reads from the CPU state block's ring after each advance
/// (ADR-009 D4, milestone P3).
struct StatePoll {
    /// Ring entries consumed (and acknowledged), the low 32 bits.
    seen: u32,
    /// Changes stamped after the last grant end, `(t, pin, level)`.
    carried: Vec<(Time, usize, Level)>,
}

/// One decoded pin-ring entry of `bbNrfPort` (`bb_nrf52_pwm.cs`): the time
/// in half-nanoseconds, the level, the kind (0 level change, 1 connect, 2
/// release), the channel, the PWM instance and the PSEL pin.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct PwmEntry {
    t_hns: u64,
    level: Level,
    kind: u32,
    channel: u32,
    instance: u32,
    pin: u32,
}

impl PwmEntry {
    fn decode(lo: u32, hi: u32) -> PwmEntry {
        PwmEntry {
            t_hns: u64::from(lo) | (u64::from(hi & 0xFFFF) << 32),
            level: Level::from_bool(hi >> 16 & 1 != 0),
            kind: hi >> 17 & 3,
            channel: hi >> 19 & 3,
            instance: hi >> 21 & 3,
            pin: hi >> 24 & 0x3F,
        }
    }

    /// The entry's time with the lattice +1 fs rule (ADR-003 D2): an
    /// instant exactly on a lattice point is reported 1 fs after it, as a
    /// GPIO stamp there is, so a change never coincides with a grant
    /// boundary and its reported time does not depend on the partition.
    fn time(&self, quantum_ns: u64) -> Time {
        let fs = self.t_hns * (FS_PER_NS / 2);
        if fs.is_multiple_of(quantum_ns * FS_PER_NS) {
            Time::from_fs(fs + 1)
        } else {
            Time::from_fs(fs)
        }
    }

    fn change(&self) -> Option<PinChange> {
        match self.kind {
            0 => Some(PinChange::PwmLevel(self.level)),
            1 => Some(PinChange::PwmConnect(self.level)),
            2 => Some(PinChange::PwmRelease),
            _ => None,
        }
    }
}

/// The reported level of one output pin through a time-ordered list of
/// driver changes (ADR-008 Amendment 9): a GPIO change shows while no PWM
/// channel drives the pin; a PWM connect or level change shows at once; a
/// release shows the GPIO's level at that instant. `changes` are `(t, seq,
/// change)`; returns the reported transitions `(t, seq, level)` (`seq` of
/// the change that made it), strictly increasing in `t`; two changes at one
/// instant that return to the level before cancel (a digital pin has two
/// levels). `gpio` and `owned` are the state before the list and are left
/// at the state after it.
fn arbitrate(
    level: Level,
    gpio: &mut Level,
    owned: &mut bool,
    changes: &[(Time, usize, PinChange)],
) -> Vec<(Time, usize, Level)> {
    let mut out: Vec<(Time, usize, Level)> = Vec::new();
    let mut cur = level;
    for &(t, seq, ch) in changes {
        let want = match ch {
            PinChange::Gpio(l) => {
                *gpio = l;
                if *owned {
                    continue;
                }
                l
            }
            PinChange::PwmConnect(l) | PinChange::PwmLevel(l) => {
                *owned = true;
                l
            }
            PinChange::PwmRelease => {
                *owned = false;
                *gpio
            }
        };
        if want == cur {
            continue;
        }
        if out.last().is_some_and(|(lt, ..)| *lt == t) {
            out.pop();
        } else {
            out.push((t, seq, want));
        }
        cur = want;
    }
    out
}

/// The grant the CPU engine is advancing and the GPIO events it has
/// received in it (ADR-017 D4). Written only on the kernel thread: reset at
/// the start of each advance, and one event pushed per GPIO event the
/// External Control client receives ([`protocol::Client::set_mirror`]).
///
/// Both Renode drives feed it (ADR-003 Amendment 13): the reset is in
/// `advance_inner`, which both run, and the push is in the client's
/// `server_request`, which answers the GPIO events that arrive during a
/// `RUN_FOR` ([`protocol::Client::run_for`]) and during a held chunk
/// ([`protocol::Client::next_held`]) alike. Its reader, the board
/// inspector, needs `--gdb`, which keeps a run on the `RUN_FOR` drive, so
/// in a `bb run` it is only read there; `tests/held.rs` checks it in both
/// drives.
#[derive(Clone, Debug, Default)]
pub struct CpuInspect {
    /// Incremented on every change below (a consistency key, D10; it is
    /// never in a response body).
    pub seq: u64,
    /// The grant `(p, g]` in ns; `None` before the first advance.
    pub grant_ns: Option<(u64, u64)>,
    /// Each pin's GPIO level at `p`, by GPIO descriptor.
    pub start_levels: Vec<bbcore::Level>,
    /// Whether a PWM channel drives each pin at `p` (ADR-008 Amendment
    /// 9), by GPIO descriptor.
    pub start_pwm_owned: Vec<bool>,
    /// This grant's raw events so far: the carried ones, then the ones
    /// the client had received before the grant, then the ones received
    /// in it, in arrival (emulation) order.
    pub events: Vec<protocol::GpioEvent>,
}

impl CpuInspect {
    /// The mirror at the start of an advance over `grant` (ADR-017 D4):
    /// each pin's `(GPIO level, PWM-owned)` by descriptor, then the events
    /// carried from the last grant end and those the client received
    /// between the grants (a brown-out's reset events, ADR-009 D7).
    fn reset(
        &mut self,
        grant: (u64, u64),
        pins: impl Iterator<Item = (Level, bool)>,
        carried: &[protocol::GpioEvent],
        buffered: &[protocol::GpioEvent],
    ) {
        self.grant_ns = Some(grant);
        self.start_levels.clear();
        self.start_pwm_owned.clear();
        for (level, owned) in pins {
            self.start_levels.push(level);
            self.start_pwm_owned.push(owned);
        }
        self.events.clear();
        self.events.extend_from_slice(carried);
        self.events.extend_from_slice(buffered);
        self.seq += 1;
    }
}

/// A GPIO change the kernel has not been given yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingEdge {
    /// The GPIO descriptor (the index into `RenodeEngine::pin_names`).
    pub pin: usize,
    pub t: bbcore::Time,
    pub level: bbcore::Level,
}

/// The pending changes of `v`, converted as `advance_inner` will convert
/// them (ADR-017 D4): `lattice_edge_time`, then `arbitrate` per pin from
/// `start_levels` and `start_pwm_owned`. `t` equals the later `pin_edge`
/// record's time.
///
/// The UART, SAADC, PWM and state descriptors are skipped, and so is an
/// event outside `[p, g)` (one stamped at the grant end belongs to the
/// next grant, lattice rule 3). A re-write of the level a pin already has
/// is not a change, two changes at one instant cancel, and a pin a PWM
/// channel drives at `p` shows no GPIO change. PWM and `#oe` changes are
/// read after the `RUN_FOR`, so they are never pending.
pub fn pending_edges(v: &CpuInspect, quantum_ns: u64) -> Vec<PendingEdge> {
    let Some((p, g)) = v.grant_ns else {
        return Vec::new();
    };
    if quantum_ns == 0 {
        return Vec::new();
    }
    let n = v.start_levels.len();
    let mut gpio_now = v.start_levels.clone();
    let mut per_pin: Vec<Vec<(Time, usize, PinChange)>> = vec![Vec::new(); n];
    for (seq, ev) in v.events.iter().enumerate() {
        if matches!(
            ev.descriptor,
            UART_EVENT_DESC | SAADC_EVENT_DESC | PWM_EVENT_DESC | STATE_EVENT_DESC
        ) {
            continue;
        }
        let Some(i) = usize::try_from(ev.descriptor).ok().filter(|i| *i < n) else {
            continue;
        };
        if ev.time_ns < p || ev.time_ns >= g {
            continue;
        }
        let level = Level::from_bool(ev.state);
        if level == gpio_now[i] {
            continue;
        }
        gpio_now[i] = level;
        let t = lattice_edge_time(ev.time_ns, quantum_ns);
        per_pin[i].push((t, seq, PinChange::Gpio(level)));
    }
    let mut out: Vec<(Time, usize, PendingEdge)> = Vec::new();
    for (i, list) in per_pin.iter().enumerate() {
        if list.is_empty() {
            continue;
        }
        let mut gpio = v.start_levels[i];
        let mut owned = v.start_pwm_owned.get(i).copied().unwrap_or(false);
        for (t, seq, level) in arbitrate(v.start_levels[i], &mut gpio, &mut owned, list) {
            out.push((t, seq, PendingEdge { pin: i, t, level }));
        }
    }
    out.sort_by_key(|e| (e.0, e.1));
    out.into_iter().map(|e| e.2).collect()
}

/// The UARTE tap's reader (ADR-008 D8): bytes consumed and the open line
/// of each UART.
struct UartPoll {
    seen: u32,
    lines: [Vec<u8>; 2],
}

/// A [`bbcore::Engine`] backed by one headless Renode process.
pub struct RenodeEngine {
    name: String,
    quantum_ns: u64,
    verify: Verify,
    /// An input was driven (`SET_STATE`) since the last advance.
    input_applied: bool,
    /// Number of cross-checks run (time + GPIO counted as one).
    verifications: u64,
    fault: Option<Fault>,
    machine: i32,
    /// `"sysbus"` bus-context descriptor, fetched on first use.
    sysbus: Option<i32>,
    host: Host,
    workdir: PathBuf,
    client: Client,
    now: Time,
    renode_ns: u64,
    promised: Time,
    pins: Vec<PinState>,
    /// Every output change of the last advance, in emulation order (ADR-003
    /// D3).
    trace: Vec<Transition>,
    /// Input transitions queued for a lattice point inside the next advance,
    /// sorted by `at_ns` (stable: delivery order within a point).
    pending: Vec<PendingInput>,
    /// Timed ADC inputs `(t_ns, pin, uV)` not yet written to the host port
    /// (ADR-005 D5), in delivery order.
    adc_batch: Vec<(u64, usize, u32)>,
    /// GPIO events stamped exactly at the last grant end: they belong to the
    /// next grant (lattice rule 3).
    carried: Vec<protocol::GpioEvent>,
    run_for_calls: u64,
    boundary_edges: u64,
    carried_edges: u64,
    /// An advance or input failed: Drop keeps `workdir` (with `renode.log`)
    /// for diagnosis.
    failed: bool,
    /// Lookahead (ADR-003 D5).
    la: Lookahead,
    /// The fresh child's startup JIT profile (ADR-004 Amendment 6).
    jit: Option<JitProfile>,
    /// What [`RenodeEngine::reconnect`] needs (ADR-004 Amendment 8).
    ec: EcConnection,
    /// [`RenodeConfig::pin_cnf_audit`].
    pin_cnf_audit: Vec<PinCnfAudit>,
    /// Mid-run `PIN_CNF` audit (ADR-008 D4): the hooks' file, how much of
    /// it has been read, and per audited pin its `PIN_CNF` as written so
    /// far and the finding last reported for it.
    pin_cnf_writes: PathBuf,
    pin_cnf_read: u64,
    pin_cnf_state: Vec<(u32, Option<String>)>,
    /// The hooks' lines `[t_ns, port, offset, value]` read and not yet
    /// consumed by the audit, and by the `#oe` outputs (ADR-009 D5; those
    /// stamped at the last grant end wait for the next grant).
    hook_audit: Vec<[u64; 4]>,
    hook_oe: Vec<[u64; 4]>,
    /// Log records not yet drained (a write stamped after the current
    /// grant's end waits for the next one).
    logs: Vec<bbcore::LogRecord>,
    /// The findings of the last end-of-run `PIN_CNF` audit (ADR-008 D4),
    /// shared with whoever holds [`RenodeEngine::pin_cnf_findings`].
    pin_cnf_findings: std::sync::Arc<Mutex<Option<Vec<PinCnfFinding>>>>,
    /// ADR-008 D7: the SAADC's loaded and traced inputs, polled after each
    /// advance.
    saadc: Option<SaadcPoll>,
    /// ADR-008 D8: the UARTE tap.
    uart: Option<UartPoll>,
    /// Breadboard's nRF52840 (ADR-009 D6): the POWER model's first refused
    /// POFCON write fails the run at its end when no state block reported it
    /// during the run (a run without the comparator's outputs, at `fast`).
    power_check: bool,
    /// ADR-009 Amendment 12: the regulator the run's idd view assumes,
    /// checked against the firmware's `DCDCEN` at the run's end.
    regulator_dcdc: Option<bool>,
    /// ADR-008 Amendment 9: the PWM pin ring.
    pwm: Option<PwmPoll>,
    /// ADR-009 D4 (milestone P3): the CPU state block's ring.
    state: Option<StatePoll>,
    /// ADR-008 D10: the GDB proxy (`bb run --gdb`).
    gdb: Option<gdb::GdbProxy>,
    /// ADR-017 D4: the grant mirror, with `inspect`.
    inspect: Option<std::sync::Arc<Mutex<CpuInspect>>>,
    /// The debug mark (a `warn` log record) has been emitted.
    gdb_marked: bool,
    /// ADR-009 D7 (Phase 2 P5): the machine is held in reset (`#bor` high).
    bor_held: bool,
    /// The `reset` records not yet drained.
    resets: Vec<bbcore::ResetRecord>,
    /// The lattice point (ns) of a brown-out hold or release in the current
    /// advance, for the lookahead audit.
    bor_at: Option<u64>,
    /// [`Drive::Held`]'s state (ADR-003 Amendment 13); `None` in the
    /// `RUN_FOR` drive.
    held: Option<HeldState>,
    /// [`RenodeConfig::log_copy`].
    log_copy: Option<PathBuf>,
    /// The release of the Renode this engine runs ([`version::resolve`]).
    renode_version: version::RenodeVersion,
    /// The `emulation Mode` line the session got, if any
    /// ([`RenodeConfig::emulation_mode`]).
    emulation_mode: Option<version::EmulationMode>,
}

/// The state of [`Drive::Held`] (ADR-003 Amendment 13).
#[derive(Debug)]
struct HeldState {
    test: HeldTest,
    /// The run's end (ns): the last chunk ends there.
    run_end_ns: u64,
    /// The reset fence's record ([`RESET_LOG`]).
    reset_log: PathBuf,
    /// The callback is registered on the current connection.
    registered: bool,
    /// A chunk's `RUN_FOR` is in flight and ends here (ns).
    in_flight_end: Option<u64>,
    /// That `RUN_FOR`'s request id.
    run_for_id: u16,
    /// An unanswered hold at `renode_ns`: its message id.
    hold: Option<u16>,
    /// A hold at a granted lattice point has been seen (the t = 0 hold
    /// comes before any).
    seen: bool,
    /// Hold answers sent, the t = 0 hold's included ([`Fault::BadHoldAck`]).
    acks: u64,
    stats: HeldStats,
}

/// The External Control connection's parameters, for reconnecting.
struct EcConnection {
    /// `bb`'s listener, which Renode's client connects to (ADR-015 D5);
    /// kept for the reconnects. `None` in process (no socket).
    listener: Option<ec::EcListener>,
    hook: Option<EcHook>,
    machine: String,
    io_timeout: Duration,
    /// [`RenodeConfig::ec_messages_per_connection`].
    messages_per_connection: u64,
    /// Connections replaced so far.
    reconnects: u64,
    /// GDB mode: no read timeout (a halted CPU holds a `RUN_FOR` open).
    no_read_timeout: bool,
    /// Each connection's message limit ([`version::message_limit`]).
    message_limit: Option<u64>,
    /// The reconnect command for this Renode ([`ec::reconnect_py`]).
    reconnect_py: &'static str,
}

/// Lookahead state of a [`RenodeEngine`].
struct Lookahead {
    cfg: LookaheadCfg,
    /// Startup snapshot (plugin loaded): self-test result.
    startup: Option<LookaheadStatus>,
    /// The snapshot of the last read, while it still describes Renode's
    /// state (no advance or `SET_STATE` since): a Query at the same time
    /// reuses it.
    cached: Option<LookaheadStatus>,
    /// The promise of the last `quiet_until`, `(from, until)`, valid for the
    /// one advance that starts at `from`.
    promise: Option<(Time, Time)>,
    /// A Query failed inside `quiet_until` (which cannot return an error):
    /// reported by the next advance.
    deferred: Option<EngineError>,
    stats: LookaheadStats,
}

static INSTANCE: AtomicU64 = AtomicU64::new(0);

fn monitor_path(p: &Path) -> Result<String, EngineError> {
    let s = p
        .to_str()
        .ok_or_else(|| EngineError::Other(format!("path is not UTF-8: {}", p.display())))?;
    if s.chars().any(|c| c.is_whitespace() || c == ';' || c == '"') {
        return Err(EngineError::Other(format!(
            "path {s:?} contains whitespace, ';' or '\"', which the Renode monitor cannot take"
        )));
    }
    Ok(s.to_string())
}

/// A path inside a single-quoted Python string of a monitor command.
fn python_path(p: &Path) -> Result<String, EngineError> {
    let s = monitor_path(p)?;
    if s.contains(['\'', '\\']) {
        return Err(EngineError::Other(format!(
            "path {s:?} contains a quote or a backslash, which a monitor Python string cannot take"
        )));
    }
    Ok(s)
}

/// Exact decimal seconds for a whole number of nanoseconds, e.g. `0.000010000`.
fn ns_to_seconds_str(ns: u64) -> String {
    format!("{}.{:09}", ns / 1_000_000_000, ns % 1_000_000_000)
}

fn log_tail(path: &Path) -> String {
    let mut s = String::new();
    if let Ok(mut f) = std::fs::File::open(path) {
        let _ = f.read_to_string(&mut s);
    }
    let lines: Vec<&str> = s.lines().collect();
    lines[lines.len().saturating_sub(30)..].join("\n")
}

/// [`Drive::Held`]'s refusals at the engine's start (ADR-003 Amendment
/// 13): the clauses of [`held_eligible`] the configuration knows (`--gdb`, a
/// brown-out input), no pool (a held run never leases), a positive run's
/// end on the lattice, and K in range. Returns the run's end in ns.
fn held_preconditions(cfg: &RenodeConfig) -> Result<u64, EngineError> {
    let refuse = |why: String| {
        EngineError::Other(format!(
            "{}: the held Renode drive: {why} (ADR-003 Amendment 13)",
            cfg.name
        ))
    };
    if let Err(r) = held_eligible(&cfg.held_facts(None)) {
        return Err(refuse(format!("{r}; {}", r.remedy())));
    }
    if cfg.pool.is_some() {
        return Err(refuse(
            "a held run never leases from a Renode pool; it starts Renode fresh \
             (RenodeConfig::pool must be None)"
                .into(),
        ));
    }
    let end = cfg.held_run_check().map_err(refuse)?;
    Ok(end.as_fs() / FS_PER_NS)
}

/// [`Transport::Inproc`]'s refusals at the engine's start (the librenode
/// trial, [`inproc`]): `--gdb`, a pool, the exposure test's listener hook,
/// a relative temporary directory, and [`inproc::precheck`]'s (Renode
/// 1.17.1 or later, librenode present, no runtime in this process yet).
/// Returns librenode's path.
fn inproc_preconditions(cfg: &RenodeConfig) -> Result<PathBuf, EngineError> {
    let refuse = |why: &str| EngineError::Other(format!("{}: {why}", cfg.name));
    if cfg.gdb.is_some() {
        return Err(refuse(inproc::GDB_REFUSAL));
    }
    if cfg.pool.is_some() {
        return Err(refuse(
            "the in-process Renode transport never leases from a pool (RenodeConfig::pool must \
             be None)",
        ));
    }
    if cfg.ec_hook.is_some() {
        return Err(refuse(
            "the in-process Renode transport has no External Control listener \
             (RenodeConfig::ec_hook must be None)",
        ));
    }
    if !std::env::temp_dir().is_absolute() {
        return Err(refuse(
            "the in-process Renode transport needs an absolute temporary directory (TMPDIR)",
        ));
    }
    let lib = inproc::precheck(&cfg.name, &cfg.renode).map_err(EngineError::Other)?;
    // stderr only: never part of the outputs.
    eprintln!(
        "{}: Renode transport inproc: librenode {} in this process (the librenode trial; no \
         External Control reconnect, no JIT startup profile, no pool lease)",
        cfg.name,
        lib.display()
    );
    if std::env::var_os(EC_MESSAGES_ENV).is_some() {
        eprintln!(
            "{}: in process: no External Control reconnect; {EC_MESSAGES_ENV} ignored",
            cfg.name
        );
    }
    Ok(lib)
}

impl RenodeEngine {
    /// Start Renode, load the platform and firmware, connect, and register the
    /// pins. Renode's virtual time is 0 and it is paused when this returns.
    pub fn start(cfg: &RenodeConfig) -> Result<RenodeEngine, EngineError> {
        let quantum_ns = cfg.quantum.as_fs() / FS_PER_NS;
        if quantum_ns == 0 || !cfg.quantum.as_fs().is_multiple_of(FS_PER_NS) {
            return Err(EngineError::Other(format!(
                "quantum {} must be a positive whole number of ns",
                cfg.quantum
            )));
        }
        // ADR-003 Amendment 13: the held drive's refusals, before anything
        // is started or written.
        let held_end_ns = match cfg.drive {
            Drive::RunFor => None,
            Drive::Held => Some(held_preconditions(cfg)?),
        };
        // The librenode trial ([`inproc`]): the in-process transport's
        // refusals, before anything is started or written.
        let inproc_lib = match cfg.transport {
            Transport::Tcp => None,
            Transport::Inproc => Some(inproc_preconditions(cfg)?),
        };
        // The Renode 1.17.1 trial ([`version`]): the release this launcher
        // belongs to, and the emulation mode line the session gets (none on
        // 1.17.0 unless the knob names a mode, so its session is main's).
        // Said on stderr only when either differs from the pinned Renode's.
        let renode_version = version::resolve(&cfg.renode);
        let emulation_mode =
            version::mode_for(renode_version, &cfg.emulation_mode).map_err(EngineError::Other)?;
        if renode_version != version::PINNED || emulation_mode.is_some() {
            eprintln!(
                "{}: Renode {renode_version} (bb is pinned to {}): {}",
                cfg.name,
                version::PINNED,
                emulation_mode.map_or_else(
                    || "no emulation Mode line".to_string(),
                    |m| format!("emulation Mode {m}")
                ),
            );
        }
        // ADC inputs are pushed only to Breadboard's ADC models (timed inputs
        // through their host ports). Renode's stock ADC path (`SetValue` at
        // each push, `bb run --adc-model stock`) was removed in Phase 2 H6
        // (ADR-015 D9).
        if !matches!(cfg.platform, Platform::Stm32f072Bb | Platform::Nrf52840Bb) {
            if let Some(p) = cfg.pins.iter().find(|p| p.direction == PinDirection::Adc) {
                return Err(EngineError::Other(format!(
                    "{}: an ADC input needs Breadboard's ADC model (the stm32f072-bb or \
                     nrf52840-bb platform); Renode's stock ADC is not supported (ADR-015 D9)",
                    p.name
                )));
            }
        }
        // Renode's LoadELF opens the firmware about a dozen times. On a slow
        // file system (WSL's /mnt/c: 10-130 ms an open or stat under host
        // load) that cost 0.1-1.1 s of startup, so bb reads it once and
        // Renode loads a copy in the workdir: the same bytes under the same
        // file name (ADR-004 Amendment 7).
        let fw_err = |e: &dyn std::fmt::Display| {
            EngineError::Other(format!("firmware {}: {e}", cfg.firmware.display()))
        };
        let fw_name = cfg
            .firmware
            .file_name()
            .ok_or_else(|| fw_err(&"no file name"))?;
        let fw_bytes = std::fs::read(&cfg.firmware).map_err(|e| fw_err(&e))?;

        let instance = INSTANCE.fetch_add(1, Ordering::Relaxed);
        let workdir =
            std::env::temp_dir().join(format!("bb-renode-{}-{instance}", std::process::id()));
        let _ = std::fs::remove_dir_all(&workdir);
        // Private and new: Renode runs the scripts in it, and `--gdb` trusts
        // the files Renode's hook and the proxy exchange there (ADR-008
        // Amendment 8). A directory left by someone else is an error, not
        // reused.
        {
            let mut b = std::fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
            b.create(&workdir).map_err(|e| {
                EngineError::Other(format!("Renode workdir {}: {e}", workdir.display()))
            })?;
        }
        let firmware = workdir.join("fw").join(fw_name);
        std::fs::create_dir_all(workdir.join("fw"))?;
        std::fs::write(&firmware, &fw_bytes)?;
        drop(fw_bytes);
        let platform = match &cfg.platform {
            Platform::Stm32f103Offline => {
                let p = workdir.join("platform.repl");
                std::fs::write(&p, STM32F103_OFFLINE_REPL)?;
                monitor_path(&p)?
            }
            Platform::Stm32f072Bb => {
                let p = workdir.join("platform.repl");
                std::fs::write(&p, STM32F072_BB_REPL)?;
                monitor_path(&p)?
            }
            Platform::Nrf52840Bb => {
                let p = workdir.join("platform.repl");
                std::fs::write(&p, NRF52840_BB_REPL)?;
                monitor_path(&p)?
            }
            Platform::Repl(p) => monitor_path(Path::new(p))?,
        };
        // ADR-015 D5: bb listens, Renode connects out. In process there is
        // no socket (the librenode trial).
        let mut listener = match cfg.transport {
            Transport::Tcp => Some(ec::EcListener::bind()?),
            Transport::Inproc => None,
        };
        let port = listener.as_ref().map_or(0, ec::EcListener::port);
        let la = &cfg.lookahead;
        if la.enabled && !la.plugin {
            return Err(EngineError::Other(
                "lookahead enabled without the lookahead plugin".into(),
            ));
        }
        // ADR-008 D10: a debugger-halted CPU breaks the lookahead plugin's
        // WFI-based promises.
        if cfg.gdb.is_some() && la.enabled {
            return Err(EngineError::Other(
                "GDB passthrough needs lookahead off (ADR-008 D10)".into(),
            ));
        }
        // ADR-008 Amendment 13: Renode's stub listener binds port 0 and logs
        // the port it got (`gdb::claim_stub` reads it). No port is chosen
        // here: a port bb picked and released could be taken by another
        // process before Renode bound it, and the run then waited out its
        // startup timeout.
        let gdb_stub = cfg.gdb.is_some();
        if !cfg.pin_cnf_audit.is_empty() && cfg.platform != Platform::Nrf52840Bb {
            return Err(EngineError::Other(
                "the PIN_CNF audit is for the nRF52840 platform only".into(),
            ));
        }
        if let Some(a) = cfg.pin_cnf_audit.iter().find(|a| nrf_pin(&a.pin).is_none()) {
            return Err(EngineError::Other(format!(
                "PIN_CNF audit: {:?} is not an nRF52840 pin name",
                a.pin
            )));
        }
        // ADR-008 D7/D8: the SAADC's loading toggles, sample records and the
        // UART lines exist on Breadboard's nRF52840 only.
        let nrf_only = cfg.uart_log
            || cfg.pwm
            || cfg.regulator_dcdc.is_some()
            || !cfg.adc_trace.is_empty()
            || cfg.pins.iter().any(|p| {
                matches!(
                    p.direction,
                    PinDirection::AdcSample | PinDirection::OutputEnable | PinDirection::State
                )
            });
        if nrf_only && cfg.platform != Platform::Nrf52840Bb {
            return Err(EngineError::Other(
                "a loading adc_in (#smp), trace_samples, UART log lines, PWM pins, #oe outputs \
                 and CPU state outputs are for the nRF52840 platform only"
                    .into(),
            ));
        }
        // ADR-009 D4: the state block's mask, one bit per bound state.
        let state_mask: u32 = cfg
            .pins
            .iter()
            .filter(|p| p.direction == PinDirection::State)
            .fold(0, |m, p| m | 1 << p.index);
        for name in &cfg.adc_trace {
            if !cfg
                .pins
                .iter()
                .any(|p| &p.name == name && p.direction == PinDirection::Adc)
            {
                return Err(EngineError::Other(format!(
                    "trace_samples: {name:?} is not an adc_in pin of this engine"
                )));
            }
        }
        let saadc_cfg = saadc_masks(cfg);
        let plugin_err = workdir.join(PLUGIN_ERR);
        // The plugin assembly holds the lookahead block and the platform's
        // Breadboard peripherals (ADR-005 D6): loaded for either.
        let plugin_cache = if la.plugin || cfg.platform.needs_plugins() {
            Some(plugin_cache_path(&cfg.renode, la.cache_dir.as_deref())?)
        } else {
            None
        };
        // ADR-004 Part B: a warm process from the pool, if one is idle and
        // matches this Renode and plugin; otherwise a fresh Renode.
        let lease = match &cfg.pool {
            // GDB mode always starts Renode fresh (its stub and the CPU's
            // debugger state belong to the process).
            Some(sock) if cfg.gdb.is_none() => {
                let key = pool::PoolKey {
                    renode: pool::canonical_renode(&cfg.renode)
                        .to_string_lossy()
                        .into_owned(),
                    plugin: plugin_cache
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned()),
                };
                match pool::Lease::acquire(sock, &key, Duration::from_secs(10)) {
                    Ok(l) => l,
                    Err(e) => {
                        eprintln!("{}: {e}; starting Renode fresh", cfg.name);
                        None
                    }
                }
            }
            _ => None,
        };
        // The loader runs before the platform, which may name the plugin's
        // types (ADR-005 D6). A pool process loaded the cached assembly at
        // pre-warm, so a lease leaves the loader out (ADR-004 "Lease" 2).
        let plugin_load = match &plugin_cache {
            Some(cache) if lease.is_none() => {
                let loader = write_plugin_loader_for(
                    &workdir,
                    cache,
                    &plugin_err,
                    cfg.transport == Transport::Inproc,
                )?;
                format!("include @{}\n", monitor_path(&loader)?)
            }
            _ => String::new(),
        };
        let (lookahead_map, plugin_arm) = if la.plugin {
            (
                format!(
                    "machine LoadPlatformDescriptionFromString \"{LOOKAHEAD_NAME}: Miscellaneous.BbLookahead @ sysbus {:#x}\"\n",
                    la.address
                ),
                format!("sysbus.{LOOKAHEAD_NAME} Arm\n"),
            )
        } else {
            (String::new(), String::new())
        };
        let extra: String = cfg.extra_monitor.iter().map(|l| format!("{l}\n")).collect();
        // ADR-008 D10: Renode's GDB stub on an internal port, never starting
        // the emulation (`autostartEmulation false`, Context 8). Amendment
        // 8: `gdb_stub.py` creates the stub only for the proxy's own
        // connection (`gdb::GdbProxy::start`).
        let gdb_handshake = gdb::StubHandshake {
            proxy_file: workdir.join("gdb-proxy"),
            log_file: workdir.join("gdb-stub.log"),
        };
        let gdb_server = if gdb_stub {
            let py = workdir.join("gdb_stub.py");
            std::fs::write(&py, gdb::GDB_STUB_PY)?;
            let wait_ms = cfg.startup_timeout.as_millis();
            gdb::stub_call(
                &python_path(&py)?,
                &python_path(&gdb_handshake.proxy_file)?,
                &python_path(&gdb_handshake.log_file)?,
                wait_ms,
            )
        } else {
            String::new()
        };
        // ADR-008 D4, mid-run: a write hook on each audited GPIO port's
        // DIR/DIRSET/DIRCLR and PIN_CNF registers appends `<t_ns> <port>
        // <offset> <value>` to a file in the workdir; the engine reads it
        // after every advance. The hook returns the value unchanged, so the
        // emulation is not affected.
        let pin_cnf_log = workdir.join(PIN_CNF_WRITES);
        // ADR-009 D5: the `#oe` outputs read the same hooks.
        let mut ports: Vec<u32> = cfg
            .pin_cnf_audit
            .iter()
            .filter_map(|a| nrf_pin(&a.pin).map(|(p, _)| p))
            .chain(
                cfg.pins
                    .iter()
                    .filter(|p| p.direction == PinDirection::OutputEnable)
                    .filter_map(|p| p.gpio.strip_prefix("gpio")?.parse().ok()),
            )
            .collect();
        ports.sort_unstable();
        ports.dedup();
        let log_path = monitor_path(&pin_cnf_log)?;
        let pin_cnf_hooks: String = ports
            .iter()
            .map(|p| {
                format!(
                    "sysbus SetHookBeforePeripheralWrite sysbus.gpio{p} \"[(f.write('%d {p} %d %d' % \
                     (machine.LocalTimeSource.ElapsedVirtualTime.Ticks, offset, value) + chr(10)), \
                     f.close()) for f in [open('{log_path}', 'a')]]\" <{:#x}, {:#x}>\n",
                    NRF_GPIO_DIR, NRF_GPIO_PIN_CNF_END
                )
            })
            .collect();
        // ADR-009 D4 (milestone P3): the CPU state block, mapped and armed
        // only on a run that binds a state output (so no other run changes).
        let state_map = if state_mask != 0 {
            format!(
                "machine LoadPlatformDescriptionFromString \"bbState: Miscellaneous.BbNrf52State \
                 @ sysbus {BB_STATE_ADDRESS:#x}\"\nsysbus.bbState Arm {state_mask}\n"
            )
        } else {
            String::new()
        };
        // ADR-003 Amendment 13, rule 3: the held drive's reset fence, a
        // hook on the machine's reset event (the RUN_FOR drive's script is
        // unchanged).
        let reset_log = workdir.join(RESET_LOG);
        let reset_hook = if held_end_ns.is_some() {
            let py = workdir.join("reset_hook.py");
            std::fs::write(&py, RESET_HOOK_PY)?;
            format!(
                "python \"exec(open('{}').read()); bb_reset_hook(monitor.Machine, '{}')\"\n",
                python_path(&py)?,
                python_path(&reset_log)?,
            )
        } else {
            String::new()
        };
        let script = format!(
            "{plugin_load}\
             mach create \"{machine}\"\n\
             machine LoadPlatformDescription @{platform}\n\
             {lookahead_map}\
             sysbus LoadELF @{elf}\n\
             {pin_cnf_hooks}\
             {state_map}\
             {reset_hook}\
             emulation SetSeed {seed}\n\
             emulation SetGlobalQuantum \"{quantum}\"\n\
             emulation SetGlobalSerialExecution true\n\
             emulation SetGlobalAdvanceImmediately true\n\
             {mode_line}\
             {gdb_server}\
             {extra}\
             {plugin_arm}\
             logLevel 2\n\
             {create_client}\n",
            machine = cfg.machine,
            elf = monitor_path(&firmware)?,
            seed = cfg.seed,
            quantum = ns_to_seconds_str(quantum_ns),
            mode_line = version::mode_line(emulation_mode),
            // In process the endpoint is opened through librenode after the
            // session (the librenode trial).
            create_client = match cfg.transport {
                Transport::Tcp => ec::create_client_line(port),
                Transport::Inproc => String::new(),
            },
        );
        let script_path = workdir.join("session.resc");
        std::fs::write(&script_path, script)?;
        let log_path = workdir.join("renode.log");

        let fail = |host: &mut Option<Host>, msg: String| -> EngineError {
            // In process, Renode's host thread may still be reading the
            // workdir (the librenode trial): then it is kept.
            let keep = host.take().is_some_and(Host::abort);
            let tail = log_tail(&log_path);
            let plugin = std::fs::read_to_string(&plugin_err)
                .map(|e| format!("\n--- lookahead plugin ---\n{e}"))
                .unwrap_or_default();
            if keep {
                eprintln!(
                    "{}: Renode left stopped in this process during its start; workdir kept: {}",
                    cfg.name,
                    workdir.display()
                );
            } else {
                let _ = std::fs::remove_dir_all(&workdir);
            }
            EngineError::Other(format!("{msg}{plugin}\n--- renode log (tail) ---\n{tail}"))
        };
        if let Some(h) = &cfg.ec_hook {
            (h.0)(EcPhase::Start, port);
        }
        let mut jit = None;
        let mut host = Some(match lease {
            Some(l) => Host::Lease(l),
            // The librenode trial: Renode in this process, on its host
            // thread, which runs the same session.
            None if cfg.transport == Transport::Inproc => {
                let cwd = std::env::current_dir().map_err(|e| {
                    EngineError::Other(format!(
                        "{}: in process: bb's working directory: {e}",
                        cfg.name
                    ))
                });
                let spawned = cwd.and_then(|cwd| {
                    inproc::Host::spawn(inproc::Session {
                        name: cfg.name.clone(),
                        lib: inproc_lib.clone().expect("checked above"),
                        workdir: workdir.clone(),
                        script: script_path.clone(),
                        log: log_path.clone(),
                        cwd,
                    })
                    .map_err(EngineError::Other)
                });
                match spawned {
                    Ok(h) => Host::InProc(h),
                    Err(e) => {
                        let _ = std::fs::remove_dir_all(&workdir);
                        return Err(e);
                    }
                }
            }
            None => {
                let log = std::fs::File::create(&log_path)?;
                let mut cmd = renode_command(&cfg.renode);
                if cfg.gdb.is_none() {
                    jit = JitProfile::for_run(cfg, instance);
                }
                if let Some(j) = &jit {
                    j.apply(&mut cmd);
                }
                // `--console` with stdin a pipe: the only monitor channel
                // is this pipe, which a reconnect uses (ADR-015 Amendment
                // 2). Renode exits when it closes.
                let child = cmd
                    .args(["--disable-xwt", "--plain", "--console", "--port", "-1"])
                    .arg(&script_path)
                    .current_dir(&workdir)
                    .stdin(Stdio::piped())
                    .stdout(log.try_clone()?)
                    .stderr(log)
                    .spawn()
                    .map_err(|e| {
                        EngineError::Other(format!("spawn {}: {e}", cfg.renode.display()))
                    })?;
                Host::Child(child)
            }
        });
        // A leased process runs the same script from its console; the
        // manager copies its output into this run's renode.log.
        if let Some(Host::Lease(l)) = host.as_mut() {
            if let Err(e) = l.start_run(
                &monitor_path(&workdir)?,
                &monitor_path(&script_path)?,
                port,
                cfg.startup_timeout,
            ) {
                return Err(fail(&mut host, format!("pooled renode: {e}")));
            }
        }

        let mut client = if let Some(Host::InProc(h)) = host.as_mut() {
            // The librenode trial: wait for the host thread to have run the
            // session and opened the endpoint.
            let wire = match h.wait_ready(Instant::now() + cfg.startup_timeout) {
                Ok(w) => w,
                Err(e) => return Err(fail(&mut host, e)),
            };
            match Client::inproc(wire, cfg.io_timeout) {
                Ok(c) => c,
                Err(e) => return Err(fail(&mut host, format!("setup failed: {e}"))),
            }
        } else {
            // Wait for Renode's External Control client (ADR-015 D5): only a
            // connection from this Renode process is accepted.
            let pid = host.as_ref().expect("host present").pid();
            let deadline = Instant::now() + cfg.startup_timeout;
            let accepted = {
                let h = host.as_mut().expect("host present");
                let listener = listener.as_mut().expect("the TCP listener");
                listener.accept_from(pid, deadline, connect_poll(), || match &mut *h {
                    Host::Child(c) => match c.try_wait() {
                        Ok(Some(status)) => Err(format!("renode exited during startup ({status})")),
                        _ => Ok(()),
                    },
                    Host::Lease(l) => l.failed_early().map_err(|e| format!("pooled renode: {e}")),
                    Host::InProc(_) => Ok(()),
                })
            };
            let stream = match accepted {
                Ok(s) => s,
                Err(e) => return Err(fail(&mut host, e)),
            };
            match Client::accept_reverse(stream, cfg.io_timeout) {
                Ok(c) => c,
                Err(e) => return Err(fail(&mut host, format!("setup failed: {e}"))),
            }
        };
        client.set_message_limit(match cfg.transport {
            Transport::Tcp => version::message_limit(renode_version),
            Transport::Inproc => None,
        });
        if let Some(Host::Lease(l)) = host.as_mut() {
            if let Err(e) = l.wait_ready() {
                return Err(fail(&mut host, format!("pooled renode: {e}")));
            }
        }

        type Setup = (Client, i32, Vec<PinState>, u64, Option<(i32, Vec<u32>)>);
        let setup = || -> Result<Setup, ProtocolError> {
            let mut client = client;
            let md = client.get_machine(&cfg.machine)?;
            let mut pins = Vec::new();
            for (i, spec) in cfg.pins.iter().enumerate() {
                if matches!(
                    spec.direction,
                    PinDirection::AdcSample | PinDirection::OutputEnable | PinDirection::State
                ) || spec.name == NRF_BOR
                {
                    // Not a GPIO event (`#bor` is not a GPIO either, ADR-009
                    // D7; it starts low): its edges come from the SAADC's
                    // acquisition ring (ADR-008 D7), from the PIN_CNF
                    // write hook (`#oe`, ADR-009 D5: DIR is 0 after reset),
                    // or from the state block (ADR-009 D4: `#run` is high
                    // after reset, the others low).
                    let level = if spec.direction == PinDirection::State && spec.index == 0 {
                        Level::High
                    } else {
                        Level::Low
                    };
                    pins.push(PinState {
                        spec: spec.clone(),
                        gpio: -1,
                        level,
                        edge_time: Time::ZERO,
                        gpio_level: level,
                        pwm_owned: false,
                        scheduled: None,
                        applied: None,
                        scheduled_uv: None,
                        applied_uv: None,
                        timed: false,
                    });
                    continue;
                }
                if spec.direction == PinDirection::Adc {
                    let adc = client.get_adc(md, &spec.gpio)?;
                    let n = client.adc_channel_count(adc)?;
                    if !(0..n).contains(&spec.index) {
                        return Err(ProtocolError::Server(format!(
                            "{}: ADC {} has {n} channels, no channel {}",
                            spec.name, spec.gpio, spec.index
                        )));
                    }
                    pins.push(PinState {
                        spec: spec.clone(),
                        gpio: adc,
                        level: Level::Low,
                        edge_time: Time::ZERO,
                        gpio_level: Level::Low,
                        pwm_owned: false,
                        scheduled: None,
                        applied: None,
                        scheduled_uv: None,
                        applied_uv: None,
                        // Every ADC input is a timed input (checked in start).
                        timed: true,
                    });
                    continue;
                }
                let gpio = client.get_gpio(md, &spec.gpio)?;
                let level = Level::from_bool(client.gpio_get_state(gpio, spec.index)?);
                if spec.direction == PinDirection::Output {
                    client.gpio_register_event(gpio, spec.index, i as i32)?;
                }
                pins.push(PinState {
                    spec: spec.clone(),
                    gpio,
                    level,
                    edge_time: Time::ZERO,
                    gpio_level: level,
                    pwm_owned: false,
                    scheduled: None,
                    applied: None,
                    scheduled_uv: None,
                    applied_uv: None,
                    timed: false,
                });
            }
            if cfg.uart_log {
                let tap = client.get_gpio(md, "bbUartLog")?;
                client.gpio_register_event(tap, 0, UART_EVENT_DESC)?;
            }
            // ADR-008 Amendment 9: the PWM pin ring's notification line.
            // Host-port registration only: no emulation state.
            if cfg.pwm {
                let sb = client.get_sysbus(md, "sysbus")?;
                let id = client.sysbus_read_u32s(sb, BB_NRF_PORT_ADDRESS, 1)?[0];
                if id != NRF_PORT_ID {
                    return Err(ProtocolError::Server(format!(
                        "bbNrfPort at {BB_NRF_PORT_ADDRESS:#x}: ID {id:#x}, expected \
                         {NRF_PORT_ID:#x} (the platform is not nrf52840-bb@4)"
                    )));
                }
                let port = client.get_gpio(md, "bbNrfPort")?;
                client.gpio_register_event(port, 0, PWM_EVENT_DESC)?;
            }
            // ADR-009 D4 (milestone P3): the state block's notification
            // line, and its setup check. Host-port registration only.
            if state_mask != 0 {
                let sb = client.get_sysbus(md, "sysbus")?;
                let w = client.sysbus_read_u32s(sb, BB_STATE_ADDRESS, 5)?;
                if w[0] != STATE_ID || w[1] & STATE_ERR_SETUP != 0 || w[4] != state_mask {
                    return Err(ProtocolError::Server(format!(
                        "bbState at {BB_STATE_ADDRESS:#x}: ID {:#x}, error {:#x}, mask {:#x} \
                         (expected {STATE_ID:#x}, no setup error, {state_mask:#x}; see the Renode \
                         log)",
                        w[0], w[1], w[4]
                    )));
                }
                let port = client.get_gpio(md, "bbState")?;
                client.gpio_register_event(port, 0, STATE_EVENT_DESC)?;
            }
            let t0 = client.get_time()?;
            // ADR-008 D7: tell the SAADC the lattice (for the TACQ >= 2 L
            // refusal), its loaded inputs (the #smp toggles) and its traced
            // inputs. Host-port configuration only: no emulation state.
            if let Some((loaded, trace)) = saadc_cfg {
                let port = client.get_gpio(md, "bbSaadcPort")?;
                client.gpio_register_event(port, 0, SAADC_EVENT_DESC)?;
                let sb = client.get_sysbus(md, "sysbus")?;
                let words = [quantum_ns as u32, loaded, trace];
                client.sysbus_write_u32s(sb, BB_ADC_PORT_ADDRESS + SAADC_CFG_LATTICE, &words)?;
                let back =
                    client.sysbus_read_u32s(sb, BB_ADC_PORT_ADDRESS + SAADC_CFG_LATTICE, 3)?;
                if back != words {
                    return Err(ProtocolError::Server(format!(
                        "SAADC host port: configuration {words:?} reads back {back:?}"
                    )));
                }
            }
            // The startup snapshot of the lookahead block: armed, self-test.
            let la = if cfg.lookahead.plugin {
                let sb = client.get_sysbus(md, "sysbus")?;
                let w = client.sysbus_read_u32s(sb, cfg.lookahead.address, 8)?;
                Some((sb, w))
            } else {
                None
            };
            Ok((client, md, pins, t0, la))
        };
        let (mut client, machine, pins, t0, la_words) = match setup() {
            Ok(v) => v,
            Err(e) => return Err(fail(&mut host, format!("setup failed: {e}"))),
        };
        // ADR-008 D10: the proxy takes the stub's only client slot before
        // the first RUN_FOR (Renode then switches the CPU to single-step
        // mode, so it parks at the start of the first RUN_FOR), and RUN_FOR
        // reads have no timeout.
        let gdb = match &cfg.gdb {
            Some(g) => {
                if let Err(e) = client.set_read_timeout(None) {
                    return Err(fail(&mut host, format!("setup failed: {e}")));
                }
                match gdb::GdbProxy::start(
                    g,
                    &gdb_handshake,
                    Instant::now() + cfg.startup_timeout,
                    cfg.inspect,
                ) {
                    Ok(px) => Some(px),
                    Err(e) => return Err(fail(&mut host, format!("GDB: {e}"))),
                }
            }
            None => None,
        };
        if t0 != 0 {
            return Err(fail(
                &mut host,
                format!("Renode virtual time is {t0} ns at start, expected 0"),
            ));
        }
        // ADR-017 D4: the grant mirror. Events received before the first
        // advance stay in the client's buffer, which seeds the mirror there.
        let inspect = cfg
            .inspect
            .then(|| std::sync::Arc::new(Mutex::new(CpuInspect::default())));
        client.set_mirror(inspect.clone());
        let mut sysbus = None;
        let mut startup = None;
        if let Some((sb, w)) = la_words {
            let st = match LookaheadStatus::from_words(0, &w) {
                Ok(st) if st.armed() => st,
                Ok(st) => {
                    return Err(fail(
                        &mut host,
                        format!(
                            "lookahead block at {:#x} is not armed (STATUS {:#x})",
                            cfg.lookahead.address, st.status
                        ),
                    ))
                }
                Err(e) => return Err(fail(&mut host, e.to_string())),
            };
            if !st.self_test_ok() {
                eprintln!(
                    "{}: lookahead self-test failed (reasons {:#04x}, see bb_lookahead.cs): \
                     no quiet promises, the board keeps the loop cap",
                    cfg.name,
                    st.self_test_failures()
                );
            }
            // Caching is best effort: a failure costs the next run the compile.
            let mut cache_err = plugin_err.clone().into_os_string();
            cache_err.push(".cache");
            if let Ok(e) = std::fs::read_to_string(&cache_err) {
                eprintln!("{}: lookahead plugin: {e}", cfg.name);
            }
            sysbus = Some(sb);
            startup = Some(st);
        }
        Ok(RenodeEngine {
            name: cfg.name.clone(),
            quantum_ns,
            verify: cfg.verify,
            input_applied: false,
            verifications: 0,
            fault: None,
            machine,
            sysbus,
            host: host.take().expect("host present"),
            workdir,
            client,
            now: Time::ZERO,
            renode_ns: 0,
            promised: Time::ZERO,
            pins,
            trace: Vec::new(),
            pending: Vec::new(),
            adc_batch: Vec::new(),
            carried: Vec::new(),
            run_for_calls: 0,
            boundary_edges: 0,
            carried_edges: 0,
            failed: false,
            jit,
            ec: EcConnection {
                listener,
                hook: cfg.ec_hook.clone(),
                machine: cfg.machine.clone(),
                io_timeout: cfg.io_timeout,
                // In process: no reconnect (the librenode trial).
                messages_per_connection: match cfg.transport {
                    Transport::Tcp => cfg.ec_messages_per_connection,
                    Transport::Inproc => 0,
                },
                reconnects: 0,
                no_read_timeout: gdb.is_some(),
                message_limit: match cfg.transport {
                    Transport::Tcp => version::message_limit(renode_version),
                    Transport::Inproc => None,
                },
                reconnect_py: ec::reconnect_py(renode_version),
            },
            la: Lookahead {
                cfg: cfg.lookahead.clone(),
                startup,
                cached: startup,
                promise: None,
                deferred: None,
                stats: LookaheadStats::default(),
            },
            pin_cnf_audit: cfg.pin_cnf_audit.clone(),
            pin_cnf_writes: pin_cnf_log,
            pin_cnf_read: 0,
            hook_audit: Vec::new(),
            hook_oe: Vec::new(),
            pin_cnf_state: vec![(NRF_PIN_CNF_RESET, None); cfg.pin_cnf_audit.len()],
            logs: Vec::new(),
            pin_cnf_findings: Default::default(),
            saadc: saadc_cfg.map(|(loaded, trace)| SaadcPoll {
                loaded,
                trace,
                acq_seen: 0,
                smp_seen: 0,
                carried: Vec::new(),
            }),
            power_check: cfg.platform == Platform::Nrf52840Bb,
            regulator_dcdc: cfg.regulator_dcdc,
            uart: cfg.uart_log.then(|| UartPoll {
                seen: 0,
                lines: [Vec::new(), Vec::new()],
            }),
            pwm: cfg.pwm.then(|| PwmPoll {
                seen: 0,
                sel: cfg
                    .pins
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.direction == PinDirection::Output)
                    .filter_map(|(i, p)| nrf_pin(&p.name).map(|(port, n)| (port << 5 | n, i)))
                    .collect(),
                carried: Vec::new(),
                unbound: 0,
            }),
            state: (state_mask != 0).then(|| StatePoll {
                seen: 0,
                carried: Vec::new(),
            }),
            gdb,
            inspect,
            gdb_marked: false,
            bor_held: false,
            resets: Vec::new(),
            bor_at: None,
            held: held_end_ns.map(|run_end_ns| HeldState {
                test: cfg.held_test,
                run_end_ns,
                reset_log,
                registered: false,
                in_flight_end: None,
                run_for_id: 0,
                hold: None,
                seen: false,
                acks: 0,
                stats: HeldStats {
                    chunk_cells: cfg.held_chunk_cells,
                    ..HeldStats::default()
                },
            }),
            log_copy: cfg.log_copy.clone(),
            renode_version,
            emulation_mode,
        })
    }

    /// The port the GDB proxy listens on (`127.0.0.1`), with `--gdb`.
    pub fn gdb_port(&self) -> Option<u16> {
        self.gdb.as_ref().map(|g| g.port())
    }

    /// The GDB session summary (shared; read it after the run), with
    /// `--gdb`.
    pub fn gdb_status(&self) -> Option<std::sync::Arc<Mutex<gdb::GdbStatus>>> {
        self.gdb.as_ref().map(|g| g.status())
    }

    /// With `inspect` and `gdb`: the proxy's stop view (ADR-017 D3).
    pub fn gdb_stop_view(&self) -> Option<gdb::SharedStopView> {
        self.gdb.as_ref().and_then(|g| g.stop_view())
    }

    /// With `inspect`: the grant mirror (ADR-017 D4).
    pub fn cpu_inspect(&self) -> Option<std::sync::Arc<Mutex<CpuInspect>>> {
        self.inspect.clone()
    }

    /// The engine-side pin names, by GPIO descriptor.
    pub fn pin_names(&self) -> Vec<String> {
        self.pins.iter().map(|p| p.spec.name.clone()).collect()
    }

    /// The lattice cell (`--renode-quantum`) in ns.
    pub fn quantum_ns(&self) -> u64 {
        self.quantum_ns
    }

    /// ADR-008 D7, after an advance to `target_ns`: fail on the host port's
    /// error word (a refused acquisition, a late push), turn the new
    /// acquisition starts of loaded inputs into `#smp` toggles (returned as
    /// `(t, pin)`, the lattice +1 fs rule of GPIO stamps) and the new samples
    /// of traced inputs into `debug` log records at their sample instants.
    fn poll_saadc(&mut self) -> Result<Vec<(Time, usize)>, EngineError> {
        let Some(mut sp) = self.saadc.take() else {
            return Ok(Vec::new());
        };
        let r = self.poll_saadc_inner(&mut sp);
        self.saadc = Some(sp);
        r
    }

    fn poll_saadc_inner(&mut self, sp: &mut SaadcPoll) -> Result<Vec<(Time, usize)>, EngineError> {
        let st = self.sysbus_read_u32s(BB_ADC_PORT_ADDRESS + SAADC_STATUS, SAADC_STATUS_WORDS)?;
        // st[k] is the word at 0x004 + 4k.
        let (err, first_ns, input, acq_n, smp_n, tacq) = (
            st[0],
            u64::from(st[1]) | (u64::from(st[2]) << 32),
            st[3],
            st[10],
            st[11],
            st[12],
        );
        if err & SAADC_ERR_TACQ != 0 {
            let l = self.quantum_ns;
            return Err(EngineError::Other(format!(
                "{}: the SAADC acquired the loaded input {} (AIN{input}) at {first_ns} ns with \
                 TACQ {} us < 2 L = {} us (ADR-008 D7: the sample cap cannot be read settled). \
                 Remedies: --renode-quantum {} (L <= TACQ / 2), or load = \"none\" on the binding \
                 (an unloaded, ideal input; run.json records it)",
                self.name,
                self.saadc_pin_name(input).unwrap_or("?"),
                tacq / 1000,
                2 * l / 1000,
                if tacq >= 2000 {
                    format!("{}us", tacq / 2000)
                } else {
                    format!("{}ns", tacq / 2)
                }
            )));
        }
        if err != 0 {
            return Err(EngineError::Protocol(format!(
                "{}: the SAADC host port reports error {err:#x} (first at {first_ns} ns, input \
                 {input})",
                self.name
            )));
        }
        let mut toggles = Vec::new();
        if sp.loaded != 0 {
            let new = acq_n.wrapping_sub(sp.acq_seen);
            if u64::from(new) > SAADC_RING {
                return Err(EngineError::Protocol(format!(
                    "{}: {new} SAADC acquisitions in one advance overflow the host port's ring \
                     of {SAADC_RING} (lower --max-quantum)",
                    self.name
                )));
            }
            for k in 0..new {
                let j = u64::from(sp.acq_seen.wrapping_add(k)) % SAADC_RING;
                let w = self.sysbus_read_u32s(BB_ADC_PORT_ADDRESS + SAADC_ACQ_RING + 16 * j, 3)?;
                let a_ns = u64::from(w[0]) | (u64::from(w[1]) << 32);
                let inp = i32::try_from(w[2] & 0xFF).unwrap_or(-1);
                let pin = self
                    .pins
                    .iter()
                    .position(|p| {
                        p.spec.direction == PinDirection::AdcSample && p.spec.index == inp
                    })
                    .ok_or_else(|| {
                        EngineError::Protocol(format!(
                            "SAADC acquisition on input {inp}, which has no #smp pin"
                        ))
                    })?;
                toggles.push((lattice_edge_time(a_ns, self.quantum_ns), pin));
            }
            sp.acq_seen = acq_n;
        }
        if sp.trace != 0 {
            let new = smp_n.wrapping_sub(sp.smp_seen);
            if u64::from(new) > SAADC_RING {
                return Err(EngineError::Protocol(format!(
                    "{}: {new} SAADC samples in one advance overflow the host port's ring of \
                     {SAADC_RING} (lower --max-quantum)",
                    self.name
                )));
            }
            for k in 0..new {
                let j = u64::from(sp.smp_seen.wrapping_add(k)) % SAADC_RING;
                let w =
                    self.sysbus_read_u32s(BB_ADC_PORT_ADDRESS + SAADC_SAMPLE_RING + 16 * j, 4)?;
                let s_ns = u64::from(w[0]) | (u64::from(w[1]) << 32);
                let uv = w[2];
                let code = i32::from((w[3] & 0xFFFF) as u16 as i16);
                let inp = (w[3] >> 16) & 0xFF;
                let chn = w[3] >> 24;
                let pin = self.saadc_pin_name(inp).unwrap_or("?").to_string();
                self.logs.push(bbcore::LogRecord {
                    t: Time::from_ns(s_ns),
                    level: bbcore::LogLevel::Debug,
                    msg: format!("saadc sample: {pin} (AIN{inp}, CH{chn}) {uv} uV, code {code}"),
                });
            }
            sp.smp_seen = smp_n;
        }
        Ok(toggles)
    }

    /// The `adc_in` pin bound to SAADC input `input`.
    fn saadc_pin_name(&self, input: u32) -> Option<&str> {
        self.pins
            .iter()
            .find(|p| {
                p.spec.direction == PinDirection::Adc
                    && u32::try_from(p.spec.index).ok() == Some(input)
            })
            .map(|p| p.spec.name.as_str())
    }

    /// ADR-008 D8: read the UARTE tap's new bytes and turn every complete
    /// line into an `info` log record at the virtual time of its `\n` (the
    /// instruction-accurate time of the write that sent it). `\r` is
    /// dropped; bytes outside printable ASCII are written `\xNN`.
    fn poll_uart(&mut self) -> Result<(), EngineError> {
        let Some(mut up) = self.uart.take() else {
            return Ok(());
        };
        let r = self.poll_uart_inner(&mut up);
        self.uart = Some(up);
        r
    }

    fn poll_uart_inner(&mut self, up: &mut UartPoll) -> Result<(), EngineError> {
        let n = self.sysbus_read_u32s(BB_UART_LOG_ADDRESS + 4, 1)?[0];
        let new = n.wrapping_sub(up.seen);
        if new == 0 {
            return Ok(());
        }
        if u64::from(new) > UART_LOG_RING {
            return Err(EngineError::Protocol(format!(
                "{}: {new} UART bytes in one advance overflow the tap's ring of {UART_LOG_RING} \
                 (lower --max-quantum)",
                self.name
            )));
        }
        // One read of the ring part that holds the new bytes (in two when
        // it wraps).
        let first = u64::from(up.seen) % UART_LOG_RING;
        let mut words = Vec::with_capacity(2 * new as usize);
        let head = (UART_LOG_RING - first).min(u64::from(new));
        words.extend(
            self.sysbus_read_u32s(BB_UART_LOG_ADDRESS + 0x100 + 8 * first, 2 * head as u32)?,
        );
        if u64::from(new) > head {
            let rest = u64::from(new) - head;
            words.extend(self.sysbus_read_u32s(BB_UART_LOG_ADDRESS + 0x100, 2 * rest as u32)?);
        }
        for e in words.chunks(2) {
            let t_ns = u64::from(e[0]) | (u64::from(e[1] & 0xFFFF) << 32);
            let uart = ((e[1] >> 16) & 0xFF) as usize;
            let b = (e[1] >> 24) as u8;
            let Some(line) = up.lines.get_mut(uart) else {
                continue;
            };
            match b {
                b'\r' => {}
                b'\n' => {
                    let text = std::mem::take(line);
                    self.logs.push(uart_record(uart, &text, t_ns));
                }
                _ => {
                    line.push(b);
                    if line.len() >= UART_LINE_MAX {
                        let text = std::mem::take(line);
                        self.logs.push(uart_record(uart, &text, t_ns));
                    }
                }
            }
        }
        up.seen = n;
        Ok(())
    }

    /// ADR-008 Amendment 9, after an advance whose events include the PWM
    /// host port's line: fail on its error word, read the pin ring's new
    /// entries and acknowledge them. Returns the bound pins' changes `(t,
    /// pin, change)` in ring (emulation) order; entries for unbound pins
    /// are counted and dropped.
    fn poll_pwm(&mut self) -> Result<Vec<(Time, usize, PinChange)>, EngineError> {
        let Some(mut pp) = self.pwm.take() else {
            return Ok(Vec::new());
        };
        let r = self.poll_pwm_inner(&mut pp);
        self.pwm = Some(pp);
        r
    }

    /// ADR-009 D4 (milestone P3), after an advance whose events include the
    /// state block's line, and after every advance with `#run` bound (Renode
    /// hooks a WFI entry only when the CPU next runs, so the SYNC read
    /// records one of this advance): fail on the error word, read the ring's
    /// new entries and acknowledge them. Returns the bound states' changes `(t,
    /// pin, level)` in ring (emulation) order, each at its exact instant by
    /// the lattice rule of GPIO events.
    fn poll_state(&mut self) -> Result<Vec<(Time, usize, Level)>, EngineError> {
        let Some(mut sp) = self.state.take() else {
            return Ok(Vec::new());
        };
        let r = self.poll_state_inner(&mut sp);
        self.state = Some(sp);
        r
    }

    fn poll_state_inner(
        &mut self,
        sp: &mut StatePoll,
    ) -> Result<Vec<(Time, usize, Level)>, EngineError> {
        let st = self.sysbus_read_u32s(BB_STATE_ADDRESS + STATE_SYNC, 2)?;
        let (count, err) = (st[0], st[1]);
        if err & STATE_ERR_OVERFLOW != 0 {
            return Err(EngineError::Protocol(format!(
                "{}: more than {STATE_RING_LEN} CPU state changes in one advance overflow the \
                 state block's ring (lower --max-quantum; ADR-009 D4)",
                self.name
            )));
        }
        if err != 0 {
            return Err(EngineError::Protocol(format!(
                "{}: the CPU state block reports error {err:#x}{}",
                self.name,
                if err & STATE_ERR_FIRMWARE != 0 {
                    " (the firmware accessed bbState, which is for the engine only)"
                } else {
                    ""
                }
            )));
        }
        let new = count.wrapping_sub(sp.seen);
        if u64::from(new) > STATE_RING_LEN {
            return Err(EngineError::Protocol(format!(
                "{}: {new} CPU state changes in one advance overflow the state block's ring of \
                 {STATE_RING_LEN} (lower --max-quantum)",
                self.name
            )));
        }
        let mut out = Vec::with_capacity(new as usize);
        if new == 0 {
            return Ok(out);
        }
        // One read of the ring part that holds the new entries (two when it
        // wraps); four words per entry.
        let first = u64::from(sp.seen) % STATE_RING_LEN;
        let head = (STATE_RING_LEN - first).min(u64::from(new));
        let mut words =
            self.sysbus_read_u32s(BB_STATE_ADDRESS + STATE_RING + 16 * first, 4 * head as u32)?;
        if u64::from(new) > head {
            let rest = u64::from(new) - head;
            words.extend(self.sysbus_read_u32s(BB_STATE_ADDRESS + STATE_RING, 4 * rest as u32)?);
        }
        self.sysbus_write_u32(BB_STATE_ADDRESS + STATE_ACK, count)?;
        sp.seen = count;
        for w in words.chunks(4) {
            let t_fs = u64::from(w[0]) | (u64::from(w[1]) << 32);
            if w[2] & 0xFF >= STATE_EVENT {
                self.power_event(t_fs, w[2] & 0xFF, w[3])?;
                continue;
            }
            let state = (w[2] & 0xFF) as i32;
            let level = Level::from_bool(w[2] >> 8 & 1 != 0);
            let Some(i) = self
                .pins
                .iter()
                .position(|p| p.spec.direction == PinDirection::State && p.spec.index == state)
            else {
                // Armed only for bound states.
                return Err(EngineError::Protocol(format!(
                    "{}: a change of CPU state {state}, which no output names",
                    self.name
                )));
            };
            // The lattice rule of GPIO events (ADR-003 D2): an instant on a
            // lattice point is reported 1 fs after it.
            let t = if t_fs.is_multiple_of(self.quantum_ns * FS_PER_NS) {
                Time::from_fs(t_fs + 1)
            } else {
                Time::from_fs(t_fs)
            };
            out.push((t, i, level));
        }
        Ok(out)
    }

    /// An event of the POWER model from the state block's ring (ADR-009
    /// D6): a `log` record of the engine at the event's time (each
    /// EVENTS_POFWARN raise, so a check can count them; an NVMC erase that
    /// POF blocked), or, for a POFCON write the model refused, the run's
    /// failure naming the write.
    fn power_event(&mut self, t_fs: u64, kind: u32, value: u32) -> Result<(), EngineError> {
        let t = Time::from_fs(t_fs);
        let (level, msg) = match kind - STATE_EVENT {
            0 => (
                bbcore::LogLevel::Info,
                format!(
                    "power: EVENTS_POFWARN (POFCON {value:#x}: POF {}, THRESHOLD {})",
                    value & 1,
                    (value >> 1) & 0xF
                ),
            ),
            1 => {
                return Err(EngineError::Protocol(format!(
                    "{}: the firmware wrote POFCON = {value:#010x} at {} ns, which the POWER model \
                     refuses: {} (ADR-009 D6)",
                    self.name,
                    t_fs / FS_PER_NS,
                    if (value >> 8) & 0xF != 0 {
                        format!(
                            "THRESHOLDVDDH {} (the high-voltage mode's threshold is not modelled; \
                             only its reset value 0 is accepted)",
                            (value >> 8) & 0xF
                        )
                    } else {
                        format!(
                            "THRESHOLD code {} with POF = 1 does not exist in normal-voltage mode \
                             (V17..V28 are codes 4..15)",
                            (value >> 1) & 0xF
                        )
                    }
                )))
            }
            2 => (
                bbcore::LogLevel::Warn,
                format!("power: NVMC erase (offset {value:#x}) blocked by POF (#pofwarn high)"),
            ),
            k => {
                return Err(EngineError::Protocol(format!(
                    "{}: an unknown POWER model event {k} in the state block's ring",
                    self.name
                )))
            }
        };
        self.logs.push(bbcore::LogRecord { t, level, msg });
        Ok(())
    }

    fn poll_pwm_inner(
        &mut self,
        pp: &mut PwmPoll,
    ) -> Result<Vec<(Time, usize, PinChange)>, EngineError> {
        let st = self.sysbus_read_u32s(BB_NRF_PORT_ADDRESS + NRF_PORT_ERROR, 2)?;
        let (err, count) = (st[0], st[1]);
        if err & NRF_PORT_ERR_OVERFLOW != 0 {
            return Err(EngineError::Protocol(format!(
                "{}: more than {NRF_PORT_RING_LEN} PWM pin changes in one advance overflow the \
                 host port's pin ring (lower --max-quantum; ADR-008 Amendment 9)",
                self.name
            )));
        }
        if err != 0 {
            return Err(EngineError::Protocol(format!(
                "{}: the PWM host port reports error {err:#x}{}",
                self.name,
                if err & NRF_PORT_ERR_FIRMWARE != 0 {
                    " (the firmware accessed bbNrfPort, which is for the engine only)"
                } else {
                    ""
                }
            )));
        }
        let new = count.wrapping_sub(pp.seen);
        if u64::from(new) > NRF_PORT_RING_LEN {
            return Err(EngineError::Protocol(format!(
                "{}: {new} PWM pin changes in one advance overflow the host port's pin ring of \
                 {NRF_PORT_RING_LEN} (lower --max-quantum)",
                self.name
            )));
        }
        let mut out = Vec::with_capacity(new as usize);
        if new == 0 {
            return Ok(out);
        }
        // One read of the ring part that holds the new entries (two when it
        // wraps).
        let first = u64::from(pp.seen) % NRF_PORT_RING_LEN;
        let head = (NRF_PORT_RING_LEN - first).min(u64::from(new));
        let mut words = self.sysbus_read_u32s(
            BB_NRF_PORT_ADDRESS + NRF_PORT_RING + 8 * first,
            2 * head as u32,
        )?;
        if u64::from(new) > head {
            let rest = u64::from(new) - head;
            words.extend(
                self.sysbus_read_u32s(BB_NRF_PORT_ADDRESS + NRF_PORT_RING, 2 * rest as u32)?,
            );
        }
        self.sysbus_write_u32(BB_NRF_PORT_ADDRESS + NRF_PORT_ACK, count)?;
        pp.seen = count;
        for w in words.chunks(2) {
            let e = PwmEntry::decode(w[0], w[1]);
            let Some(ch) = e.change() else {
                return Err(EngineError::Protocol(format!(
                    "{}: PWM pin-ring entry of unknown kind {} ({e:?})",
                    self.name, e.kind
                )));
            };
            match pp.sel.iter().find(|(s, _)| *s == e.pin) {
                Some(&(_, i)) => out.push((e.time(self.quantum_ns), i, ch)),
                None => {
                    if pp.unbound == 0 {
                        eprintln!(
                            "{}: PWM{} channel {} drives P{}.{:02}, which no binding names (its \
                             changes are not reported)",
                            self.name,
                            e.instance,
                            e.channel,
                            e.pin >> 5,
                            e.pin & 31
                        );
                    }
                    pp.unbound += 1;
                }
            }
        }
        Ok(out)
    }

    /// Read the `PIN_CNF` write hooks' new lines (ADR-008 D4) and turn each
    /// write that leaves an audited pin disagreeing with its binding (or
    /// disagreeing differently) into a `warn`/`error` log record stamped
    /// with the write's own virtual time (the lattice rule of GPIO events:
    /// a stamp on a lattice point is reported 1 fs after it). That time does
    /// not depend on the grant partition. Only complete lines are consumed.
    /// Read the `PIN_CNF` write hooks' new complete lines into the audit's
    /// and the `#oe` outputs' queues (each `[t_ns, port, offset, value]`).
    fn read_hook_lines(&mut self) -> Result<(), EngineError> {
        let oe = self
            .pins
            .iter()
            .any(|p| p.spec.direction == PinDirection::OutputEnable);
        if self.pin_cnf_audit.is_empty() && !oe {
            return Ok(());
        }
        let len = match std::fs::metadata(&self.pin_cnf_writes) {
            Ok(m) => m.len(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        if len <= self.pin_cnf_read {
            return Ok(());
        }
        let mut f = std::fs::File::open(&self.pin_cnf_writes)?;
        std::io::Seek::seek(&mut f, std::io::SeekFrom::Start(self.pin_cnf_read))?;
        let mut buf = String::new();
        f.read_to_string(&mut buf)?;
        let Some(end) = buf.rfind('\n') else {
            return Ok(());
        };
        self.pin_cnf_read += end as u64 + 1;
        for line in buf[..end].lines() {
            let bad = || EngineError::Protocol(format!("PIN_CNF write hook: bad line {line:?}"));
            let v: Vec<u64> = line
                .split_whitespace()
                .map(|x| x.parse().map_err(|_| bad()))
                .collect::<Result<_, _>>()?;
            let [t_ns, port, offset, value] = v[..] else {
                return Err(bad());
            };
            let w = [t_ns, port, offset, value];
            if !self.pin_cnf_audit.is_empty() {
                self.hook_audit.push(w);
            }
            if oe {
                self.hook_oe.push(w);
            }
        }
        Ok(())
    }

    /// ADR-009 D5 (milestone P2): the `#oe` changes of the `PIN_CNF` writes
    /// read so far (and those carried from the last grant end), each at its
    /// write's virtual time by the lattice rule of GPIO events; a write
    /// stamped at the grant end `t` itself belongs to the next grant (rule
    /// 3). Returns `(edge_time, pin, level)` in write order; a write that
    /// leaves `DIR` as it was is no change.
    fn oe_changes(&mut self, t: Time) -> Result<Vec<(Time, usize, Level)>, EngineError> {
        let mut out = Vec::new();
        let lines = std::mem::take(&mut self.hook_oe);
        let target_ns = t.as_fs() / FS_PER_NS;
        for (k, w) in lines.iter().enumerate() {
            let [t_ns, port, offset, value] = *w;
            if t_ns > target_ns {
                return Err(EngineError::Protocol(format!(
                    "PIN_CNF write at {t_ns} ns, after the grant end {target_ns} ns"
                )));
            }
            if t_ns == target_ns {
                // Lattice rule 3: this write and every later one belong to
                // the next grant.
                self.hook_oe = lines[k..].to_vec();
                break;
            }
            let value = value as u32;
            let edge_time = lattice_edge_time(t_ns, self.quantum_ns);
            for i in 0..self.pins.len() {
                let spec = &self.pins[i].spec;
                if spec.direction != PinDirection::OutputEnable {
                    continue;
                }
                let n = spec.index as u32;
                if spec.gpio != format!("gpio{port}") {
                    continue;
                }
                let bit = value >> n & 1 != 0;
                let old = self.pins[i].gpio_level == Level::High;
                let dir = match offset {
                    NRF_GPIO_DIR => bit,
                    NRF_GPIO_DIRSET if bit => true,
                    NRF_GPIO_DIRCLR if bit => false,
                    o if o == NRF_GPIO_PIN_CNF + 4 * u64::from(n) => value & 1 != 0,
                    _ => continue,
                };
                if dir == old {
                    continue;
                }
                self.pins[i].gpio_level = Level::from_bool(dir);
                out.push((edge_time, i, Level::from_bool(dir)));
            }
        }
        Ok(out)
    }

    /// Read the `PIN_CNF` write hooks' new lines (ADR-008 D4) and turn each
    /// write that leaves an audited pin disagreeing with its binding (or
    /// disagreeing differently) into a `warn`/`error` log record stamped
    /// with the write's own virtual time (the lattice rule of GPIO events:
    /// a stamp on a lattice point is reported 1 fs after it). That time does
    /// not depend on the grant partition. Only complete lines are consumed.
    fn poll_pin_cnf_writes(&mut self) -> Result<(), EngineError> {
        if self.pin_cnf_audit.is_empty() {
            return Ok(());
        }
        self.read_hook_lines()?;
        for [t_ns, port, offset, value] in std::mem::take(&mut self.hook_audit) {
            let value = value as u32;
            let t = lattice_edge_time(t_ns, self.quantum_ns);
            for i in 0..self.pin_cnf_audit.len() {
                let Some((p, n)) = nrf_pin(&self.pin_cnf_audit[i].pin) else {
                    continue;
                };
                if u64::from(p) != port {
                    continue;
                }
                let bit = value >> n & 1 != 0;
                let old = self.pin_cnf_state[i].0;
                let cnf = match offset {
                    NRF_GPIO_DIR => (old & !1) | u32::from(bit),
                    NRF_GPIO_DIRSET if bit => old | 1,
                    NRF_GPIO_DIRCLR if bit => old & !1,
                    o if o == NRF_GPIO_PIN_CNF + 4 * u64::from(n) => value,
                    _ => continue,
                };
                self.pin_cnf_state[i].0 = cnf;
                let finding = pin_cnf_check(&self.name, &self.pin_cnf_audit[i], cnf);
                let msg = finding.as_ref().map(|f| f.msg.clone());
                if msg == self.pin_cnf_state[i].1 {
                    continue;
                }
                self.pin_cnf_state[i].1 = msg;
                if let Some(f) = finding {
                    self.logs.push(bbcore::LogRecord {
                        t,
                        level: f.level,
                        msg: f.msg.replacen("PIN_CNF audit:", "PIN_CNF write:", 1),
                    });
                }
            }
        }
        Ok(())
    }

    /// The findings of the end-of-run `PIN_CNF` audit (ADR-008 D4): a
    /// handle that stays valid after the engine is moved into a scheduler.
    /// `None` until [`bbcore::Engine::end_of_run`] has run the audit (or
    /// when no pin is audited); then the findings in audit order, empty when
    /// every pin agrees.
    pub fn pin_cnf_findings(&self) -> std::sync::Arc<Mutex<Option<Vec<PinCnfFinding>>>> {
        self.pin_cnf_findings.clone()
    }

    /// Read `PIN_CNF` of every audited pin (a pure `SYSTEM_BUS` read: the
    /// register has no read side effect) and check it (ADR-008 D4).
    pub fn pin_cnf_audit(&mut self) -> Result<Vec<PinCnfFinding>, EngineError> {
        let audit = self.pin_cnf_audit.clone();
        let mut out = Vec::new();
        for a in &audit {
            let (port, n) = nrf_pin(&a.pin).ok_or_else(|| {
                EngineError::Other(format!("PIN_CNF audit: {}: not an nRF pin", a.pin))
            })?;
            let cnf = self.sysbus_read_u32s(nrf_pin_cnf_address(port, n), 1)?[0];
            out.extend(pin_cnf_check(&self.name, a, cnf));
        }
        Ok(out)
    }

    /// The lookahead block's startup snapshot (self-test result), if the
    /// plugin is loaded.
    pub fn lookahead_startup(&self) -> Option<LookaheadStatus> {
        self.la.startup
    }

    /// Lookahead counters.
    pub fn lookahead_stats(&self) -> LookaheadStats {
        self.la.stats
    }

    /// Read the lookahead block now (a Query: one `SYSTEM_BUS` read of 8
    /// dwords). A pure read for the emulation; it resets the block's
    /// first-exit latch. Errors if the plugin is not loaded.
    pub fn lookahead_query(&mut self) -> Result<LookaheadStatus, EngineError> {
        if !self.la.cfg.plugin {
            return Err(EngineError::Other("lookahead plugin not loaded".into()));
        }
        let w = self.sysbus_read_u32s(self.la.cfg.address, 8)?;
        self.la.stats.reads += 1;
        let st = LookaheadStatus::from_words(self.renode_ns, &w)?;
        self.la.cached = Some(st);
        Ok(st)
    }

    /// `quiet_until` (ADR-003 D5) with errors.
    fn quiet_inner(&mut self, now: Time) -> Result<Time, EngineError> {
        // Outputs change right after `now`: an event stamped at the last
        // grant end is reported at `now + 1 fs` (lattice rule 3).
        // So does a PWM pin change past the last grant end (ADR-008
        // Amendment 9), which is due before the next clock limit.
        // So does a `#oe` change of a PIN_CNF write stamped at the last grant
        // end (ADR-009 D5).
        if !self.carried.is_empty()
            || self.saadc.as_ref().is_some_and(|s| !s.carried.is_empty())
            || self.pwm.as_ref().is_some_and(|p| !p.carried.is_empty())
            || !self.hook_oe.is_empty()
            || self.state.as_ref().is_some_and(|p| !p.carried.is_empty())
        {
            return Ok(now);
        }
        let st = match self.la.cached {
            Some(st) if st.at_ns == self.renode_ns => st,
            _ => self.lookahead_query()?,
        };
        self.la.stats.queries += 1;
        // ADR-009 D7: held in reset, the machine runs nothing and every
        // peripheral is in its reset state, so no output changes before an
        // input does (the release is `#bor`'s fall). The block reports the
        // halted CPU, which vetoes its own promise.
        let held = self.bor_held && st.status & LookaheadStatus::HALTED != 0;
        let p_ns = if held {
            Some(u64::MAX)
        } else {
            st.promise_ns()
        };
        let Some(mut p_ns) = p_ns else {
            return Ok(now);
        };
        if let Some(Fault::StretchPromise { ns }) = self.fault {
            p_ns = p_ns.saturating_add(ns);
            self.fault = None;
        }
        // The promise assumes constant inputs: an input already queued for
        // a lattice point inside the window ends it there.
        if let Some(first) = self.pending.first() {
            p_ns = p_ns.min(first.at_ns);
        }
        let until = promise_time(p_ns);
        if until <= now {
            return Ok(now);
        }
        self.la.promise = Some((now, until));
        self.la.stats.promises += 1;
        Ok(until)
    }

    /// The audit after an advance from `from` that followed the promise
    /// `until` (ADR-003 D5.4): no output change and no WFI exit before
    /// `until`. Leaves the post-advance snapshot cached for the next Query.
    fn audit(&mut self, from: Time, until: Time) -> Result<(), EngineError> {
        self.la.stats.audits += 1;
        let broken = |at: Time| EngineError::PromiseBroken {
            promised: until,
            at,
        };
        // ADR-009 D7: a brown-out is an input. The promise held while the
        // inputs were constant: up to the lattice point where `#bor` changed
        // (a producer that runs first stops there, ADR-003 D5), whose reset
        // changes the outputs at once (1 fs after it) and leaves WFI there.
        let until = match self.bor_at {
            Some(ns) => until.min(Time::from_ns(ns)),
            None => until,
        };
        if let Some(tr) = self.trace.iter().find(|tr| tr.t > from && tr.t < until) {
            return Err(broken(tr.t));
        }
        // A change stamped at the grant end executed right after it.
        let carried_at = Time::from_ns(self.renode_ns) + Time::from_fs(1);
        if (!self.carried.is_empty() || !self.hook_oe.is_empty()) && carried_at < until {
            return Err(broken(carried_at));
        }
        // A PWM pin change recorded past the grant end (ADR-008 Amendment 9),
        // or a CPU state change (ADR-009 D4).
        let past = self
            .pwm
            .as_ref()
            .and_then(|p| p.carried.iter().map(|c| c.0).min())
            .into_iter()
            .chain(
                self.state
                    .as_ref()
                    .and_then(|p| p.carried.iter().map(|c| c.0).min()),
            )
            .min();
        if let Some(at) = past {
            if at < until {
                return Err(broken(at));
            }
        }
        let st = self.lookahead_query()?;
        if let Some(e) = st.first_exit_ns.map(Time::from_ns) {
            if e < until {
                return Err(broken(e));
            }
        }
        Ok(())
    }

    /// Renode's virtual time as tracked by the engine, in ns. Always
    /// `floor(now / 1 ns)`.
    pub fn renode_time_ns(&self) -> u64 {
        self.renode_ns
    }

    /// Query Renode's virtual time (ns) over the API.
    pub fn query_renode_time_ns(&mut self) -> Result<u64, EngineError> {
        self.client.get_time().map_err(proto)
    }

    /// External Control connections replaced so far (ADR-004 Amendment 8).
    pub fn ec_reconnects(&self) -> u64 {
        self.ec.reconnects
    }

    /// Messages sent on the current External Control connection.
    pub fn ec_messages_sent(&self) -> u64 {
        self.client.messages_sent()
    }

    /// Number of `RUN_FOR` requests sent so far.
    pub fn run_for_calls(&self) -> u64 {
        self.run_for_calls
    }

    /// Edges stamped on a lattice point and therefore reported 1 fs after
    /// it (lattice rule 1).
    pub fn boundary_edges(&self) -> u64 {
        self.boundary_edges
    }

    /// GPIO events stamped exactly at a grant end and carried over to the
    /// next grant (lattice rule 3).
    pub fn carried_edges(&self) -> u64 {
        self.carried_edges
    }

    /// External Control connections refused so far: their socket did not
    /// belong to this engine's Renode (ADR-015 D5). 0 in process.
    pub fn ec_refused(&self) -> u64 {
        self.ec.listener.as_ref().map_or(0, ec::EcListener::refused)
    }

    /// The port of `bb`'s External Control listener (`127.0.0.1`); 0 in
    /// process (no listener).
    pub fn ec_port(&self) -> u16 {
        self.ec.listener.as_ref().map_or(0, ec::EcListener::port)
    }

    /// Number of time/GPIO cross-checks run so far (see [`Verify`]).
    pub fn verifications(&self) -> u64 {
        self.verifications
    }

    /// How this engine advances Renode (ADR-003 Amendment 13).
    pub fn drive(&self) -> Drive {
        if self.held.is_some() {
            Drive::Held
        } else {
            Drive::RunFor
        }
    }

    /// The held drive's counters so far (`None` in the `RUN_FOR` drive).
    pub fn held_stats(&self) -> Option<HeldStats> {
        self.held.as_ref().map(|h| HeldStats {
            reconnects: self.ec.reconnects,
            ..h.stats
        })
    }

    /// Replace the External Control connection now (engine tests: the held
    /// drive refuses it with a chunk in flight, ADR-003 Amendment 13).
    #[doc(hidden)]
    pub fn reconnect_external_control(&mut self) -> Result<(), EngineError> {
        self.reconnect()
    }

    /// Arm a test fault (see [`Fault`]). Replaces any armed fault.
    #[doc(hidden)]
    pub fn inject_fault(&mut self, fault: Fault) {
        self.fault = Some(fault);
    }

    fn sysbus_id(&mut self) -> Result<i32, EngineError> {
        if let Some(id) = self.sysbus {
            return Ok(id);
        }
        let id = self
            .client
            .get_sysbus(self.machine, "sysbus")
            .map_err(proto)?;
        self.sysbus = Some(id);
        Ok(id)
    }

    /// Read `count` 32-bit words at absolute address `address` over the
    /// External Control `SYSTEM_BUS` command (global bus context). A pure
    /// read for memory and for peripherals whose reads have no side effects.
    pub fn sysbus_read_u32s(&mut self, address: u64, count: u32) -> Result<Vec<u32>, EngineError> {
        let id = self.sysbus_id()?;
        self.client
            .sysbus_read_u32s(id, address, count)
            .map_err(proto)
    }

    /// Write one 32-bit word at absolute address `address` (global bus
    /// context). Changes emulation state: never called by the kernel path.
    pub fn sysbus_write_u32(&mut self, address: u64, value: u32) -> Result<(), EngineError> {
        let id = self.sysbus_id()?;
        self.client
            .sysbus_write_u32(id, address, value)
            .map_err(proto)
    }

    fn pin_index(&self, name: &str) -> Option<usize> {
        self.pins.iter().position(|p| p.spec.name == name)
    }

    /// Directory with the generated script and `renode.log`. Removed on drop
    /// unless the engine failed.
    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    /// The process id of this engine's Renode. In process (the librenode
    /// trial) it is bb's own: never signal it.
    pub fn renode_pid(&self) -> u32 {
        self.host.pid()
    }

    /// The Renode process was leased from a warm pool (ADR-004 Part B)
    /// rather than spawned for this engine.
    pub fn leased(&self) -> bool {
        matches!(self.host, Host::Lease(_))
    }

    /// Renode runs in this process through librenode ([`Transport::Inproc`],
    /// the librenode trial).
    pub fn in_process(&self) -> bool {
        matches!(self.host, Host::InProc(_))
    }

    /// The release of the Renode this engine runs (the 1.17.1 trial,
    /// [`version::resolve`]).
    pub fn renode_version(&self) -> version::RenodeVersion {
        self.renode_version
    }

    /// The `emulation Mode` line the session got (`None`: no line,
    /// Renode's default; [`RenodeConfig::emulation_mode`]).
    pub fn emulation_mode(&self) -> Option<version::EmulationMode> {
        self.emulation_mode
    }

    /// Mark the engine failed and attach the Renode log tail (and where the
    /// full log is kept) to an error from the running phase.
    fn failure(&mut self, e: EngineError) -> EngineError {
        self.failed = true;
        let exited = self.host.status_note();
        let log = self.workdir.join("renode.log");
        let msg = format!(
            "{e}\n--- {exited}renode log kept at {} (tail) ---\n{}",
            log.display(),
            log_tail(&log)
        );
        match e {
            EngineError::Protocol(_) => EngineError::Protocol(msg),
            _ => EngineError::Other(msg),
        }
    }
}

fn proto(e: ProtocolError) -> EngineError {
    match e {
        ProtocolError::Io(e) => EngineError::Io(e),
        ProtocolError::Server(m) => EngineError::Protocol(m),
    }
}

impl Engine for RenodeEngine {
    fn name(&self) -> &str {
        &self.name
    }

    fn next_safe_time(&mut self, _now: Time) -> Time {
        // ADR-003 D4: every change of a grant is reported in the trace with
        // its lattice-rule time, so any grant is safe. This is not a promise
        // that outputs stay constant (the firmware may change an output at
        // any instruction); consumers later in the plan order apply each
        // change at its time.
        self.promised = Time::MAX;
        self.promised
    }

    fn read_output_trace(&mut self) -> Result<Option<Vec<Transition>>, EngineError> {
        Ok(Some(self.trace.clone()))
    }

    fn grant_lattice(&self) -> Option<Time> {
        Some(Time::from_ns(self.quantum_ns))
    }

    /// The mid-run `PIN_CNF` findings (ADR-008 D4) up to the current time;
    /// one stamped after it (a write at the grant end, lattice rule) waits
    /// for the next advance.
    fn drain_logs(&mut self) -> Vec<bbcore::LogRecord> {
        let now = self.now;
        let (ready, later) = std::mem::take(&mut self.logs)
            .into_iter()
            .partition(|r| r.t <= now);
        self.logs = later;
        ready
    }

    /// ADR-009 D7: the brown-out's `reset` records (hold and release).
    fn drain_resets(&mut self) -> Vec<bbcore::ResetRecord> {
        let now = self.now;
        let (ready, later) = std::mem::take(&mut self.resets)
            .into_iter()
            .partition(|r| r.t <= now);
        self.resets = later;
        ready
    }

    /// ADR-005 D3: an ADC input on Breadboard's model is sampled. The model
    /// reads it only at its sample instants, each a clock limit at or after
    /// the lookahead promise, and a push changes nothing else in Renode.
    fn input_is_sampled(&self, pin: &str) -> bool {
        self.pins
            .iter()
            .any(|p| p.spec.name == pin && p.spec.direction == PinDirection::Adc && p.timed)
    }

    fn advance_to(&mut self, t: Time) -> Result<(), EngineError> {
        // A grant outside the promise or off the lattice is the caller's
        // error; Renode was not touched, so there is no log worth keeping.
        if t <= self.now || t > self.promised {
            return Err(EngineError::Protocol(format!(
                "advance_to({t}) outside ({}, {}]",
                self.now, self.promised
            )));
        }
        if !t.as_fs().is_multiple_of(self.quantum_ns * FS_PER_NS) {
            return Err(EngineError::Protocol(format!(
                "advance_to({t}) is not on the grant lattice {} (a RUN_FOR must never \
                 end off the lattice, ADR-003 D2)",
                Time::from_ns(self.quantum_ns)
            )));
        }
        if let Some(e) = self.la.deferred.take() {
            return Err(self.failure(e));
        }
        // ADR-003 Amendment 13: the held drive takes one cell per advance,
        // within the run's end it was started with, and no fault but its
        // own negative control (the backstop of the CLI's predicate).
        if let Some(h) = &self.held {
            let end = Time::from_ns(h.run_end_ns);
            if self
                .fault
                .is_some_and(|f| !matches!(f, Fault::BadHoldAck { .. }))
            {
                return Err(EngineError::Protocol(format!(
                    "held drive: {}; {}",
                    HeldRefusal::Fault,
                    HeldRefusal::Fault.remedy()
                )));
            }
            if t > end {
                return Err(EngineError::Protocol(format!(
                    "held drive: advance_to({t}) is past the run's end {end}, which is fixed \
                     when the engine starts; a resumed run must use the run-for drive \
                     (ADR-003 Amendment 13)"
                )));
            }
            let l = Time::from_ns(self.quantum_ns);
            if t != self.now + l {
                return Err(EngineError::Protocol(format!(
                    "held drive: advance_to({t}) from {} is not one lattice cell ({l}): {}; {} \
                     (ADR-003 Amendment 13)",
                    self.now,
                    HeldRefusal::NotOneCell,
                    HeldRefusal::NotOneCell.remedy()
                )));
            }
        }
        // A promise holds for the one advance that starts where it was given.
        // An advance past it means the kernel did not use it: with several
        // promises the quiet set is the one that gives the longest grant
        // (ADR-014 D3), so a shorter promise may be left out, and this
        // engine's inputs are then not held constant by anyone. A used
        // promise always covers the grant (`t <= floor_L(until)`).
        let promise = self
            .la
            .promise
            .take()
            .filter(|(from, until)| *from == self.now && t <= *until);
        let from = self.now;
        self.la.cached = None;
        self.advance_inner(t).map_err(|e| self.failure(e))?;
        self.poll_pin_cnf_writes().map_err(|e| self.failure(e))?;
        if let Some((_, until)) = promise {
            if let Err(e) = self.audit(from, until) {
                return Err(match e {
                    EngineError::PromiseBroken { .. } => {
                        self.failed = true;
                        e
                    }
                    e => self.failure(e),
                });
            }
        }
        // A brown-out applied before this advance (at its start) or in it.
        self.bor_at = None;
        Ok(())
    }

    /// ADR-003 D5: while the CPU sleeps in WFI with nothing pending or
    /// queued, it executes nothing (so no output changes) before the clock
    /// source's nearest limit. Returns `now` (no promise) without the
    /// plugin, with lookahead off, in the held drive, after a failed
    /// self-test, when the engine is not at `now`, or when an output change
    /// carried over from the last grant end is due right after `now`.
    fn quiet_until(&mut self, now: Time) -> Time {
        self.la.promise = None;
        // ADR-003 Amendment 13, "No promise": inside a hold the sync phase
        // has taken every due action out of the queue, so the block could
        // miss stock actions still to run at `now`. The held drive gives
        // none (and in its one-cell runs the kernel never asks).
        let usable = self.la.cfg.enabled
            && self.held.is_none()
            && self.la.startup.is_some_and(|s| s.self_test_ok())
            && self.la.deferred.is_none()
            && now == self.now;
        if !usable {
            return now;
        }
        match self.quiet_inner(now) {
            Ok(t) => t,
            Err(e) => {
                self.la.deferred = Some(e);
                now
            }
        }
    }

    fn read_outputs(&mut self) -> Result<PinSignals, EngineError> {
        Ok(self
            .pins
            .iter()
            .filter(|p| {
                matches!(
                    p.spec.direction,
                    PinDirection::Output
                        | PinDirection::AdcSample
                        | PinDirection::OutputEnable
                        | PinDirection::State
                )
            })
            .map(|p| {
                (
                    p.spec.name.clone(),
                    PinSignal::digital(p.level, p.edge_time),
                )
            })
            .collect())
    }

    fn apply_inputs(&mut self, inputs: &PinSignals) -> Result<(), EngineError> {
        self.apply_inner(inputs).map_err(|e| self.failure(e))
    }

    fn apply_input_trace(
        &mut self,
        base: &PinSignals,
        trace: &[Transition],
    ) -> Result<(), EngineError> {
        self.apply_trace_inner(base, trace)
            .map_err(|e| self.failure(e))
    }

    /// The end-of-run cross-check of [`Verify::Edges`] and [`Verify::Final`]
    /// (with [`Verify::Every`] the last advance has just been checked).
    fn end_of_run(&mut self) -> Result<(), EngineError> {
        // ADR-003 Amendment 13: the held drive checks the run's end, then
        // answers its last hold and waits for its last chunk, so Renode is
        // paused at the end as in the RUN_FOR drive before the reads below.
        self.held_finish().map_err(|e| self.failure(e))?;
        // The librenode trial: CoreCLR's fault handlers still intact at the
        // end (stderr only).
        if self.in_process() {
            if let Err(e) = inproc::check_fault_handlers() {
                eprintln!("{}: at the run's end: {e}", self.name);
            }
        }
        if self.ec.reconnects > 0 {
            // stderr only: never part of the outputs.
            eprintln!(
                "{}: External Control reconnected {} times (every {} messages, ADR-004 \
                 Amendment 8)",
                self.name, self.ec.reconnects, self.ec.messages_per_connection
            );
        }
        // ADR-008 D4: read after the last grant, so it changes no result.
        if !self.pin_cnf_audit.is_empty() {
            let found = self.pin_cnf_audit().map_err(|e| self.failure(e))?;
            *self
                .pin_cnf_findings
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(found);
        }
        // ADR-009 D6: a POFCON write the POWER model refused fails the run
        // (read after the last grant, so it changes no result).
        if self.power_check {
            let w = self
                .sysbus_read_u32s(NRF_POWER_HOST + 0x0C, 1)
                .map_err(|e| self.failure(e))?;
            if w[0] & 1 != 0 {
                let r = self
                    .sysbus_read_u32s(NRF_POWER_HOST + 0x18, 3)
                    .map_err(|e| self.failure(e))?;
                let t_ns = u64::from(r[1]) | (u64::from(r[2]) << 32);
                return self.power_event(t_ns * FS_PER_NS, STATE_EVENT + 1, r[0]);
            }
        }
        // ADR-009 Amendment 12 (decision D-close 3): the supply mode the
        // run's idd view draws must match the firmware's regulator setting.
        if let Some(dcdc) = self.regulator_dcdc {
            let r = self
                .sysbus_read_u32s(NRF_POWER_HOST + 0x2C, 4)
                .map_err(|e| self.failure(e))?;
            let (now, sets) = (r[0] & 1 == 1, r[1]);
            let t_ns = u64::from(r[2]) | (u64::from(r[3]) << 32);
            let why = match (dcdc, now, sets) {
                (false, _, n) if n > 0 => Some(format!(
                    "the firmware enabled the DC/DC regulator (POWER.DCDCEN = 1, first at {t_ns} ns, \
                     {n} write(s)), but the run's idd view draws the LDO's figures: select the \
                     part's power mode \"dcdc\" ([instances.\"<ref>\"] power_mode)"
                )),
                (true, false, _) => Some(format!(
                    "the run's idd view draws the DC/DC regulator's figures, but the firmware {} \
                     (POWER.DCDCEN = 0 at the run's end): it runs on the LDO; select the part's \
                     power mode \"ldo\" or enable the DC/DC in the firmware",
                    if sets == 0 {
                        "never enabled it".to_string()
                    } else {
                        format!("cleared it after {sets} write(s) that set it")
                    }
                )),
                _ => None,
            };
            if let Some(w) = why {
                return Err(EngineError::Protocol(format!(
                    "{}: {w} (ADR-009 Amendment 12)",
                    self.name
                )));
            }
        }
        if self.verify == Verify::Every {
            return Ok(());
        }
        let r = self.verify_time().and_then(|()| self.verify_pins());
        self.verifications += 1;
        r.map_err(|e| self.failure(e))
    }
}

impl RenodeEngine {
    /// `GET_TIME` must equal the tracked time.
    fn verify_time(&mut self) -> Result<(), EngineError> {
        let vt = self.client.get_time().map_err(proto)?;
        if vt != self.renode_ns {
            return Err(EngineError::Protocol(format!(
                "verify: Renode virtual time {vt} ns, expected {} ns",
                self.renode_ns
            )));
        }
        Ok(())
    }

    /// `GPIO GET_STATE` of every output pin must equal the tracked level,
    /// or, for a pin with an event carried over to the next grant (lattice
    /// rule 3), the level of its last carried event: Renode already shows it.
    fn verify_pins(&mut self) -> Result<(), EngineError> {
        // The bus descriptor, fetched once (not once per cross-check).
        let bus = if self.pins.iter().any(|p| p.timed) {
            Some(self.sysbus_id()?)
        } else {
            None
        };
        for (i, p) in self.pins.iter().enumerate() {
            if p.spec.direction == PinDirection::Adc && p.timed {
                // The host port: the channel's latest timed input, and no
                // timed input that came too late for a sample (ADR-005 D5.3).
                let ch = u64::try_from(p.spec.index).unwrap_or(0);
                let id = bus.expect("fetched above for a timed pin");
                let got = self
                    .client
                    .sysbus_read_u32s(id, BB_ADC_PORT_ADDRESS + 0x100 + 4 * ch, 1)
                    .map_err(proto)?[0];
                let err = self
                    .client
                    .sysbus_read_u32s(id, BB_ADC_PORT_ADDRESS + 4, 4)
                    .map_err(proto)?;
                if err[0] != 0 {
                    return Err(EngineError::Protocol(format!(
                        "verify: {}: the ADC host port reports error {:#x} (first at {} ns, \
                         channel {}): a timed input arrived after a sample it would have changed",
                        p.spec.name,
                        err[0],
                        u64::from(err[1]) | (u64::from(err[2]) << 32),
                        err[3]
                    )));
                }
                if let Some(want) = p.applied_uv {
                    if got != want {
                        return Err(EngineError::Protocol(format!(
                            "verify: {}: ADC channel {} holds {got} uV at {} ns, pushed {want} uV",
                            p.spec.name, p.spec.index, self.renode_ns
                        )));
                    }
                }
                continue;
            }
            if p.spec.direction != PinDirection::Output {
                continue;
            }
            // The GPIO's own level (a pin a PWM channel drives reports the
            // channel's, which Renode's GPIO does not show; ADR-008
            // Amendment 9).
            let want = self
                .carried
                .iter()
                .rev()
                .find(|e| e.descriptor == i as i32)
                .map_or(p.gpio_level, |e| Level::from_bool(e.state));
            let s = self
                .client
                .gpio_get_state(p.gpio, p.spec.index)
                .map_err(proto)?;
            if Level::from_bool(s) != want {
                return Err(EngineError::Protocol(format!(
                    "verify: {}: Renode reports {s} at {} ns but events say {want:?}",
                    p.spec.name, self.renode_ns
                )));
            }
        }
        Ok(())
    }

    /// One `RUN_FOR` from the tracked time to `to_ns` (a lattice point);
    /// collects the GPIO events it produced.
    fn run_to(
        &mut self,
        to_ns: u64,
        events: &mut Vec<protocol::GpioEvent>,
    ) -> Result<(), EngineError> {
        if to_ns <= self.renode_ns {
            return Ok(());
        }
        if self.held.is_some() {
            return self.run_to_held(to_ns, events);
        }
        let mut ns = to_ns - self.renode_ns;
        if let Some(Fault::RunForExtraNs { at, ns: extra }) = self.fault {
            if Time::from_ns(to_ns) >= at {
                ns += extra;
                self.fault = None;
            }
        }
        self.reconnect_if_due()?;
        if let Some(g) = &self.gdb {
            g.before_run_for(self.renode_ns, to_ns)
                .map_err(|e| EngineError::Protocol(format!("GDB: {e}")))?;
        }
        let r = self.client.run_for(ns).map_err(proto);
        if let Some(g) = &self.gdb {
            let what = g
                .after_run_for()
                .map_err(|e| EngineError::Protocol(format!("GDB: {e}")))?;
            // ADR-008 D10, Amendment 7: the debug mark, once, at the start
            // of the first RUN_FOR in (or before) which the debugger did
            // something that can change results.
            if let (Some(what), false) = (what, self.gdb_marked) {
                self.gdb_marked = true;
                self.logs.push(bbcore::LogRecord {
                    t: Time::from_ns(self.renode_ns),
                    level: bbcore::LogLevel::Warn,
                    msg: format!(
                        "debug run: GDB: {what} in ({} ns, {to_ns} ns]: a stop inside a Renode \
                         time slice or a change of the CPU's state, so results from here on may \
                         differ from a run without GDB and must not be compared against \
                         references (bb run --gdb, ADR-008 D10)",
                        self.renode_ns
                    ),
                });
            }
        }
        r?;
        self.run_for_calls += 1;
        self.renode_ns = to_ns;
        events.extend(self.client.take_events());
        Ok(())
    }

    /// [`Drive::Held`]'s Renode step of an advance (ADR-003 Amendment 13,
    /// "The drive"): answer the hold at `renode_ns` if one is open (at a
    /// chunk's end, then wait for that chunk's `RUN_FOR`), start a chunk if
    /// none is in flight, and return with Renode held at `to_ns`, one cell
    /// on, every GPIO event of the cell received. The exchange at `to_ns`
    /// then runs while Renode is held there.
    fn run_to_held(
        &mut self,
        to_ns: u64,
        events: &mut Vec<protocol::GpioEvent>,
    ) -> Result<(), EngineError> {
        // `advance_to` refuses anything else first; this is the backstop.
        if to_ns != self.renode_ns + self.quantum_ns {
            return Err(EngineError::Protocol(format!(
                "held drive: a step from {} ns to {to_ns} ns is not one lattice cell \
                 (ADR-003 Amendment 13)",
                self.renode_ns
            )));
        }
        let mut h = self.held.take().expect("the held drive");
        let r = self.held_step(&mut h, to_ns);
        self.held = Some(h);
        r?;
        self.renode_ns = to_ns;
        events.extend(self.client.take_events());
        Ok(())
    }

    fn held_step(&mut self, h: &mut HeldState, to_ns: u64) -> Result<(), EngineError> {
        if let Some(mid) = h.hold.take() {
            self.held_ack(h, mid)?;
            if h.in_flight_end == Some(self.renode_ns) {
                self.finish_chunk(h)?;
            }
        }
        if h.in_flight_end.is_none() {
            self.start_chunk(h)?;
        }
        loop {
            match self.client.next_held(h.run_for_id).map_err(proto)? {
                protocol::Held::Hold { mid, callback, ns } => {
                    if callback != HOLD_ID {
                        return Err(EngineError::Protocol(format!(
                            "held drive: a hold for callback {callback}, expected {HOLD_ID}"
                        )));
                    }
                    if ns == to_ns {
                        h.seen = true;
                        h.stats.holds += 1;
                        if h.test.noop {
                            self.held_ack(h, mid)?;
                            if h.in_flight_end == Some(to_ns) {
                                self.finish_chunk(h)?;
                            }
                        } else {
                            h.hold = Some(mid);
                        }
                        return Ok(());
                    }
                    if ns == self.renode_ns && !h.seen {
                        // The first RUN_FOR of a time source runs a
                        // zero-length sync phase at t = 0 (Renode 1.17.0
                        // `TimeSourceBase`: `updateNearestSyncPoint` starts
                        // false): no cell ends here, so it is answered at
                        // once.
                        h.stats.stray += 1;
                        self.held_ack(h, mid)?;
                        continue;
                    }
                    return Err(EngineError::Protocol(format!(
                        "held drive: a hold at {ns} ns, expected {to_ns} ns (Renode at {} ns)",
                        self.renode_ns
                    )));
                }
                protocol::Held::RunForDone => {
                    return Err(EngineError::Protocol(format!(
                        "held drive: the chunk's RUN_FOR ended before {to_ns} ns (Renode at {} \
                         ns, the chunk's end {:?} ns)",
                        self.renode_ns, h.in_flight_end
                    )));
                }
            }
        }
    }

    /// Answer the hold `mid`, or, for [`Fault::BadHoldAck`]'s `nth` answer,
    /// answer it wrongly.
    fn held_ack(&mut self, h: &mut HeldState, mid: u16) -> Result<(), EngineError> {
        h.acks += 1;
        if let Some(Fault::BadHoldAck { nth, kind }) = self.fault {
            if nth == h.acks {
                self.fault = None;
                eprintln!(
                    "{}: Fault::BadHoldAck: hold answer {nth} (id {mid:#06x}) sent as {kind:?}",
                    self.name
                );
                return self.client.ack_hold_bad(mid, kind).map_err(proto);
            }
        }
        self.client.ack_hold(mid).map_err(proto)
    }

    /// With Renode paused at a chunk boundary: the reset fence's check, a
    /// due reconnect, the registration on a connection that has none, and
    /// the next chunk's `RUN_FOR`, sent without waiting: K cells, or the
    /// cells left before the run's end.
    fn start_chunk(&mut self, h: &mut HeldState) -> Result<(), EngineError> {
        self.reset_fence(h)?;
        let before = self.ec.reconnects;
        self.reconnect_if_due()?;
        if self.ec.reconnects != before {
            h.registered = false;
        }
        if !h.registered {
            self.client.register_time_elapsed(HOLD_ID).map_err(proto)?;
            h.registered = true;
            h.stats.registrations += 1;
        }
        let l = self.quantum_ns;
        let left = h.run_end_ns.saturating_sub(self.renode_ns) / l;
        if left == 0 {
            return Err(EngineError::Protocol(format!(
                "held drive: no cell left before the run's end {} ns",
                h.run_end_ns
            )));
        }
        let n = if h.test.noop {
            1
        } else {
            h.stats.chunk_cells.min(left)
        };
        h.run_for_id = self.client.send_run_for(n * l).map_err(proto)?;
        h.in_flight_end = Some(self.renode_ns + n * l);
        h.stats.chunks += 1;
        self.run_for_calls += 1;
        Ok(())
    }

    /// After the chunk's last hold was answered: wait for its `RUN_FOR`'s
    /// answer (Renode paused). GPIO events that arrive first (of
    /// synced-state actions due at the chunk's end that ran after the
    /// hold, stamped there) stay in the client for the next advance, where
    /// they are reported 1 fs after it (lattice rule 1), as the `RUN_FOR`
    /// drive carries them (rule 3).
    fn finish_chunk(&mut self, h: &mut HeldState) -> Result<(), EngineError> {
        match self.client.next_held(h.run_for_id).map_err(proto)? {
            protocol::Held::RunForDone => {
                h.in_flight_end = None;
                Ok(())
            }
            protocol::Held::Hold { ns, .. } => Err(EngineError::Protocol(format!(
                "held drive: a hold at {ns} ns after the chunk's end {:?} ns",
                h.in_flight_end
            ))),
        }
    }

    /// The reset fence (ADR-003 Amendment 13, rule 3), with Renode paused:
    /// the hook must be armed, and a machine reset that bb did not make (a
    /// firmware `SYSRESETREQ` or a watchdog; bb makes none in the held
    /// drive) fails the run. Off in an engine-test configuration, where the
    /// resets are only counted.
    fn reset_fence(&mut self, h: &mut HeldState) -> Result<(), EngineError> {
        let text = std::fs::read_to_string(&h.reset_log).unwrap_or_default();
        let mut lines = text.lines();
        if lines.next() != Some("armed") {
            return Err(EngineError::Protocol(format!(
                "held drive: the reset fence's hook is not armed ({} has no `armed` line; \
                 see renode.log)",
                h.reset_log.display()
            )));
        }
        let resets: Vec<&str> = lines.filter(|l| !l.is_empty()).collect();
        h.stats.resets = resets.len() as u64;
        match resets.first() {
            Some(at) if !h.test.no_reset_fence => Err(EngineError::Protocol(format!(
                "held drive: Renode's machine was reset at {at} ns by something other than bb \
                 (a firmware SYSRESETREQ or a watchdog). In the held drive bb's work at that \
                 lattice point ran before the reset, where the run-for drive runs it after, so \
                 an input applied there may be lost; run with --renode-drive run-for \
                 (ADR-003 Amendment 13, rule 3)"
            ))),
            _ => Ok(()),
        }
    }

    /// [`bbcore::Engine::end_of_run`]'s part in the held drive (ADR-003
    /// Amendment 13, "The end"): check that the run ended at the end the
    /// engine was started with, before the last hold is answered (so Renode
    /// never runs past the last grant on that error path either); then
    /// answer it, wait for the last chunk's `RUN_FOR`, so Renode is paused
    /// at the end as after the `RUN_FOR` drive's last `RUN_FOR`, and check
    /// the reset fence. Prints the drive's summary line on stderr.
    fn held_finish(&mut self) -> Result<(), EngineError> {
        let Some(mut h) = self.held.take() else {
            return Ok(());
        };
        let r = self.held_finish_inner(&mut h);
        let st = HeldStats {
            reconnects: self.ec.reconnects,
            ..h.stats
        };
        // stderr only: never part of the outputs. The gates read it.
        eprintln!(
            "{}: held drive: mode={} k={} holds={} chunks={} registrations={} stray={} \
             reconnects={} resets={} (ADR-003 Amendment 13)",
            self.name,
            if h.test.noop { "noop" } else { "held" },
            st.chunk_cells,
            st.holds,
            st.chunks,
            st.registrations,
            st.stray,
            st.reconnects,
            st.resets
        );
        self.held = Some(h);
        r
    }

    fn held_finish_inner(&mut self, h: &mut HeldState) -> Result<(), EngineError> {
        if self.renode_ns != h.run_end_ns {
            return Err(EngineError::Protocol(format!(
                "held drive: the run ended at {} ns, but the engine was started for a run to \
                 {} ns (ADR-003 Amendment 13)",
                self.renode_ns, h.run_end_ns
            )));
        }
        // Events of the last exchange's nested requests stay in the client,
        // where the RUN_FOR drive leaves those of its requests made while
        // paused at the end; only events after the last hold are carried.
        let nested = self.client.take_events();
        if let Some(mid) = h.hold.take() {
            self.held_ack(h, mid)?;
        }
        match h.in_flight_end {
            None => {}
            Some(end) if end == self.renode_ns => self.finish_chunk(h)?,
            Some(end) => {
                return Err(EngineError::Protocol(format!(
                    "held drive: the run ended at {} ns, before its chunk's end {end} ns",
                    self.renode_ns
                )))
            }
        }
        // Events of synced-state actions due at the end that ran after the
        // last hold: stamped at the end, they belong to the next grant
        // (lattice rule 3), as in the RUN_FOR drive.
        for e in self.client.take_events() {
            if e.time_ns != self.renode_ns {
                return Err(EngineError::Protocol(format!(
                    "held drive: an event at {} ns after the end {} ns",
                    e.time_ns, self.renode_ns
                )));
            }
            self.carried.push(e);
        }
        self.client.restore_events(nested);
        self.reset_fence(h)
    }

    /// Replace the External Control connection once it has carried
    /// [`RenodeConfig::ec_messages_per_connection`] messages. Called right
    /// before a `RUN_FOR`, so Renode is paused.
    fn reconnect_if_due(&mut self) -> Result<(), EngineError> {
        let n = self.ec.messages_per_connection;
        if n == 0 || self.client.messages_sent() < n {
            return Ok(());
        }
        self.reconnect()
    }

    /// Close the External Control connection and open a new one while
    /// Renode is paused (ADR-004 Amendment 8). Renode 1.17.0's server
    /// leaks receive-thread stack per message ([`protocol::EC_MESSAGE_LIMIT`]);
    /// a new connection gets a new receive thread.
    ///
    /// Renode's External Control is a client of `bb`'s listener (ADR-015
    /// D5). When `bb` closes the connection, Renode disposes the client's
    /// command handlers and threads and does not reconnect by itself
    /// (`Disconnect(State.Disposed)`). Once those threads are gone the
    /// engine has Renode restart the same client object
    /// ([`ec::RECONNECT_PY`], or [`ec::RECONNECT_PY_STATE`] on Renode
    /// 1.17.1, [`ec::reconnect_py`]: through the child's console pipe, or the
    /// pool's `RECONNECT`), and accepts its new connection, from Renode's
    /// process only. Descriptors (machine, GPIO, ADC, bus) belong to the
    /// handlers and are fetched again. The GPIO event hooks registered on
    /// the first connection stay on the pins and send through that same
    /// object, so they are not registered again (that would report every
    /// edge twice). Nothing here touches emulation state: no time passes
    /// and no peripheral is accessed, so results never depend on when (or
    /// whether) the engine reconnects.
    fn reconnect(&mut self) -> Result<(), EngineError> {
        // The librenode trial: no socket, no receive thread, and a reopened
        // endpoint would drop the events of the hooks bound to the old one.
        if self.in_process() {
            return Err(EngineError::Protocol(
                "no External Control reconnect in process (the librenode trial)".into(),
            ));
        }
        // ADR-003 Amendment 13: with a held chunk in flight, closing the
        // connection releases the open hold without arming the next, so
        // Renode would run on past the grant and then deadlock in
        // `DisposeHandlers`. The held drive reconnects only at chunk starts.
        if let Some(end) = self.held.as_ref().and_then(|h| h.in_flight_end) {
            return Err(EngineError::Protocol(format!(
                "held drive: no External Control reconnect while a chunk's RUN_FOR (to {end} ns) \
                 is in flight (ADR-003 Amendment 13)"
            )));
        }
        let pending_events = self.client.take_events();
        self.client.close();
        let pid = self.host.pid();
        let limit = self.ec.io_timeout.min(Duration::from_secs(30));
        if !ec::wait_ec_closed(pid, limit) {
            return Err(EngineError::Protocol(format!(
                "{}External Control reconnect: Renode did not close the old connection",
                self.host.status_note()
            )));
        }
        let n = self.ec.reconnects + 1;
        if let Some(h) = &self.ec.hook {
            (h.0)(EcPhase::Reconnect(n), self.ec_port());
        }
        match &mut self.host {
            Host::Child(c) => {
                use std::io::Write;
                let sent = c.stdin.as_mut().map(|i| {
                    i.write_all(format!("{}\n", self.ec.reconnect_py).as_bytes())
                        .and_then(|()| i.flush())
                });
                if !matches!(sent, Some(Ok(()))) {
                    return Err(EngineError::Protocol(format!(
                        "External Control reconnect: Renode's console pipe: {sent:?}"
                    )));
                }
            }
            Host::Lease(l) => l
                .reconnect()
                .map_err(|e| EngineError::Protocol(format!("External Control reconnect: {e}")))?,
            Host::InProc(_) => unreachable!("refused above"),
        }
        let deadline = Instant::now() + limit;
        let host = &mut self.host;
        let stream = self
            .ec
            .listener
            .as_mut()
            .expect("the TCP listener")
            .accept_from(
                pid,
                deadline,
                Duration::from_millis(1),
                || match &mut *host {
                    Host::Child(c) => match c.try_wait() {
                        Ok(Some(status)) => Err(format!(
                            "renode exited while reconnecting External Control ({status})"
                        )),
                        _ => Ok(()),
                    },
                    Host::Lease(_) | Host::InProc(_) => Ok(()),
                },
            )
            .map_err(|e| {
                EngineError::Protocol(format!(
                    "External Control reconnect: {e}\n--- renode log (tail) ---\n{}",
                    log_tail(&self.workdir.join("renode.log"))
                ))
            })?;
        let mut client = Client::reverse(stream, self.ec.io_timeout).map_err(proto)?;
        client.set_message_limit(self.ec.message_limit);
        // ADR-017 D4: before the new client makes any request. The events
        // restored below are already in the mirror.
        client.set_mirror(self.inspect.clone());
        if self.ec.no_read_timeout {
            client.set_read_timeout(None).map_err(proto)?;
        }
        let md = client.get_machine(&self.ec.machine).map_err(proto)?;
        for p in &mut self.pins {
            p.gpio = match p.spec.direction {
                PinDirection::Adc => client.get_adc(md, &p.spec.gpio).map_err(proto)?,
                PinDirection::AdcSample | PinDirection::OutputEnable | PinDirection::State => -1,
                _ if p.spec.name == NRF_BOR => -1,
                _ => client.get_gpio(md, &p.spec.gpio).map_err(proto)?,
            };
        }
        if self.sysbus.is_some() {
            self.sysbus = Some(client.get_sysbus(md, "sysbus").map_err(proto)?);
        }
        client.restore_events(pending_events);
        self.machine = md;
        self.client = client;
        self.ec.reconnects += 1;
        // A new connection has a new time-elapsed command with no callback.
        if let Some(h) = self.held.as_mut() {
            h.registered = false;
        }
        Ok(())
    }

    /// ADR-009 D7 (Phase 2 P5): `#bor` rose (`enter`: hold the machine in
    /// reset) or fell (release it), applied while Renode is paused on its
    /// lattice point `ceil_L(t)` (the input rule of ADR-003 D2). The POWER
    /// model resets the machine (every peripheral and the CPU; RAM and flash
    /// are kept), sets RESETREAS to 0, halts the CPU on a hold and releases
    /// it on a release; the state block records the state outputs low on a
    /// hold and `#run` high on a release, the GPIO port reports its outputs'
    /// reset levels as GPIO events, both at this lattice point (reported
    /// 1 fs after it, like any change stamped there). Here: every `#oe` falls
    /// with the reset (`PIN_CNF` is 0x2, an input: D5), the `PIN_CNF`
    /// audit's state returns to the reset value without a finding (the
    /// `reset` record says why), the inputs driven high are driven again (a
    /// reset clears a GPIO port's input levels), and a `reset` record.
    fn brown_out(&mut self, enter: bool) -> Result<(), EngineError> {
        if enter == self.bor_held {
            return Ok(());
        }
        // A `#bor` pin keeps the run-for drive (`held_eligible`, refused at
        // start; ADR-003 Amendment 13).
        debug_assert!(self.held.is_none(), "a brown-out in the held drive");
        let at_ns = self.renode_ns;
        if enter && self.pins.iter().any(|p| p.pwm_owned) {
            return Err(EngineError::Protocol(format!(
                "{}: a brown-out at {at_ns} ns while a PWM channel drives a bound pin is not                  modelled (ADR-009 D7)",
                self.name
            )));
        }
        // The PIN_CNF writes before the reset first (the audit's findings
        // and the `#oe` lines up to this instant).
        self.poll_pin_cnf_writes()?;
        self.read_hook_lines()?;
        self.sysbus_write_u32(NRF_POWER_HOST + 0x24, if enter { 1 } else { 2 })?;
        let mut held = self.sysbus_read_u32s(NRF_POWER_HOST + 0x24, 1)?[0] == 1;
        if matches!(self.fault, Some(Fault::BorReadback)) {
            self.fault = None;
            held = !enter;
        }
        if held != enter {
            return Err(EngineError::Protocol(format!(
                "{}: the POWER model did not {} the machine at {at_ns} ns (brown-out control                  reads {}; ADR-009 D7)",
                self.name,
                if enter { "hold" } else { "release" },
                u32::from(held)
            )));
        }
        if self
            .pins
            .iter()
            .any(|p| p.spec.direction == PinDirection::OutputEnable)
        {
            for port in 0..2u64 {
                self.hook_oe.push([at_ns, port, NRF_GPIO_DIR, 0]);
            }
        }
        self.pin_cnf_state.fill((NRF_PIN_CNF_RESET, None));
        for i in 0..self.pins.len() {
            let p = &self.pins[i];
            if p.spec.direction == PinDirection::Input
                && p.spec.name != NRF_BOR
                && p.spec.name != NRF_POFWARN
                && p.applied == Some(Level::High)
            {
                self.client
                    .gpio_set_state(p.gpio, p.spec.index, true)
                    .map_err(proto)?;
            }
        }
        self.bor_held = enter;
        self.bor_at = Some(at_ns);
        self.input_applied = true;
        self.la.cached = None;
        self.resets.push(bbcore::ResetRecord {
            t: Time::from_ns(at_ns),
            phase: if enter {
                bbcore::ResetPhase::Enter
            } else {
                bbcore::ResetPhase::Exit
            },
        });
        Ok(())
    }

    fn set_input(&mut self, i: usize, value: InputValue) -> Result<(), EngineError> {
        let InputValue::Level(level) = value;
        if self.pins[i].spec.name == NRF_BOR {
            self.pins[i].applied = Some(level);
            return self.brown_out(level == Level::High);
        }
        let p = &self.pins[i];
        self.client
            .gpio_set_state(p.gpio, p.spec.index, level == Level::High)
            .map_err(proto)?;
        self.pins[i].applied = Some(level);
        self.input_applied = true;
        // The input may wake the CPU (EXTI -> NVIC): a cached lookahead
        // snapshot no longer describes Renode.
        self.la.cached = None;
        Ok(())
    }

    fn advance_inner(&mut self, t: Time) -> Result<(), EngineError> {
        let start_ns = self.renode_ns;
        let target_ns = t.as_fs() / FS_PER_NS;
        // ADR-017 D4: the grant mirror starts over: this grant, the pins'
        // GPIO levels and PWM ownership at its start, and the events it
        // begins with (carried, then received between the grants). The
        // same in the held drive (ADR-003 Amendment 13), whose advance is
        // one cell: the cell's events reach the mirror from `next_held` as
        // they do from `run_for`, and the events stamped at a chunk's end
        // that arrive after its last hold arrive in the next advance, after
        // this reset, stamped at its start, as carried events are.
        if let Some(m) = &self.inspect {
            m.lock().unwrap_or_else(|e| e.into_inner()).reset(
                (start_ns, target_ns),
                self.pins.iter().map(|p| (p.gpio_level, p.pwm_owned)),
                &self.carried,
                self.client.buffered_events(),
            );
        }
        // Events carried over from the previous grant end come first: they
        // are stamped `start_ns` (lattice rule 3).
        let mut events = std::mem::take(&mut self.carried);
        // Timed ADC inputs go to the model before Renode runs (ADR-005 D5).
        self.flush_adc_batch()?;
        // Split the advance at each queued input's lattice point and drive
        // the input while Renode is paused there (ADR-003 D2: never early).
        // Every segment ends on the lattice at or before `t`.
        while let Some(at_ns) = self.pending.first().map(|p| p.at_ns) {
            if at_ns > target_ns {
                break;
            }
            self.run_to(at_ns, &mut events)?;
            while self.pending.first().is_some_and(|p| p.at_ns == at_ns) {
                let p = self.pending.remove(0);
                self.set_input(p.pin, p.value)?;
            }
        }
        self.run_to(target_ns, &mut events)?;
        // ADR-009 D7: a brown-out applied at the grant end itself (after the
        // last RUN_FOR) reported its reset's GPIO events while Renode was
        // paused there; they are stamped `target_ns`, so they are carried
        // (lattice rule 3). Empty otherwise.
        events.extend(self.client.take_events());
        // ADR-008 D8: the UART tap's line toggled (a line ended).
        let uart_due = events.iter().any(|e| e.descriptor == UART_EVENT_DESC);
        // ADR-008 D7: the SAADC recorded an acquisition or a sample, or
        // set an error bit.
        let saadc_due = events.iter().any(|e| e.descriptor == SAADC_EVENT_DESC);
        // ADR-008 Amendment 9: the PWM pin ring has entries (or an error).
        let pwm_due = events.iter().any(|e| e.descriptor == PWM_EVENT_DESC);
        // ADR-009 D4: the CPU state ring has entries (or an error).
        let state_due = events.iter().any(|e| e.descriptor == STATE_EVENT_DESC);
        events.retain(|e| {
            e.descriptor != UART_EVENT_DESC
                && e.descriptor != SAADC_EVENT_DESC
                && e.descriptor != PWM_EVENT_DESC
                && e.descriptor != STATE_EVENT_DESC
        });
        if let Some(Fault::DropGpioEvent { at_ns }) = self.fault {
            if let Some(k) = events.iter().position(|e| e.time_ns >= at_ns) {
                events.remove(k);
                self.fault = None;
            }
        }
        let check = match self.verify {
            Verify::Every => true,
            Verify::Edges => !events.is_empty() || self.input_applied,
            Verify::Final => false,
        };
        self.input_applied = false;
        self.renode_ns = target_ns;
        if check {
            self.verify_time()?;
        }
        self.trace.clear();
        // Per pin: the time of its last change in this grant.
        let mut last_change: Vec<Option<Time>> = vec![None; self.pins.len()];
        // Per pin: the time of its last GPIO change in this grant, and the
        // drivers' changes (GPIO and PWM, ADR-008 Amendment 9) to arbitrate.
        let mut last_gpio: Vec<Option<Time>> = vec![None; self.pins.len()];
        let mut gpio_now: Vec<Level> = self.pins.iter().map(|p| p.gpio_level).collect();
        let mut changes: Vec<(Time, usize, PinChange)> = Vec::new();
        for ev in events {
            let i = usize::try_from(ev.descriptor)
                .ok()
                .filter(|i| *i < self.pins.len())
                .ok_or_else(|| {
                    EngineError::Protocol(format!("GPIO event with unknown descriptor {ev:?}"))
                })?;
            if ev.time_ns < start_ns || ev.time_ns > target_ns {
                return Err(EngineError::Protocol(format!(
                    "{}: edge at {} ns reported outside the grant [{start_ns}, {target_ns}] ns",
                    self.pins[i].spec.name, ev.time_ns
                )));
            }
            // Lattice rule 3: a change stamped exactly at the grant end
            // happened after the re-sync there, so it belongs to the next
            // grant. Renode already shows it; the kernel sees it next grant.
            if ev.time_ns == target_ns {
                self.carried.push(ev);
                self.carried_edges += 1;
                continue;
            }
            let level = Level::from_bool(ev.state);
            if level == gpio_now[i] {
                continue; // not a change (e.g. re-write of the same value)
            }
            // Lattice rules 1 and 2. A stamp at `start_ns` (the previous
            // boundary, a lattice point) becomes `now + 1 fs`, inside this
            // grant.
            let edge_time = lattice_edge_time(ev.time_ns, self.quantum_ns);
            if edge_time.as_fs() % (self.quantum_ns * FS_PER_NS) == 1 {
                self.boundary_edges += 1;
            }
            // Two changes stamped in one slice would share a time: Renode's
            // stamps cannot order them (ADR-003 D2/D3).
            if last_gpio[i].is_some_and(|t| edge_time <= t) {
                return Err(EngineError::Protocol(format!(
                    "{}: two changes stamped in the same Renode slice ({} ns); the edge-stamp \
                     resolution is the quantum, lower --renode-quantum",
                    self.pins[i].spec.name, ev.time_ns
                )));
            }
            last_gpio[i] = Some(edge_time);
            gpio_now[i] = level;
            changes.push((edge_time, i, PinChange::Gpio(level)));
        }
        // ADR-008 Amendment 9: the PWM channels' pin changes of this advance
        // (and those carried from the last grant end), each at its exact
        // instant; one past the grant end belongs to the next grant.
        if self.pwm.is_some() {
            let mut pwm = std::mem::take(&mut self.pwm.as_mut().expect("some").carried);
            if pwm_due {
                pwm.extend(self.poll_pwm()?);
            }
            let mut carried = Vec::new();
            for c in pwm {
                if c.0 > t {
                    carried.push(c);
                } else {
                    changes.push(c);
                }
            }
            self.pwm.as_mut().expect("some").carried = carried;
        }
        // Per pin, in time order (stable: emulation order at one instant),
        // the reported level: the GPIO's unless a PWM channel drives it.
        // The trace keeps emulation order at one instant across pins (the
        // order of the changes), as before PWM pins existed.
        changes.sort_by_key(|c| c.0);
        let mut per_pin: Vec<Vec<(Time, usize, PinChange)>> = vec![Vec::new(); self.pins.len()];
        for (seq, (at, i, ch)) in changes.into_iter().enumerate() {
            per_pin[i].push((at, seq, ch));
        }
        let mut reported: Vec<(Time, usize, usize, Level)> = Vec::new();
        for (i, list) in per_pin.into_iter().enumerate() {
            if list.is_empty() {
                continue;
            }
            let pin = &mut self.pins[i];
            for (at, seq, level) in
                arbitrate(pin.level, &mut pin.gpio_level, &mut pin.pwm_owned, &list)
            {
                last_change[i] = Some(at);
                pin.level = level;
                pin.edge_time = at;
                reported.push((at, seq, i, level));
            }
        }
        debug_assert!(self
            .pins
            .iter()
            .zip(&gpio_now)
            .all(|(p, g)| p.gpio_level == *g));
        reported.sort_by_key(|r| (r.0, r.1));
        for (at, _, i, level) in reported {
            self.trace.push(Transition {
                t: at,
                pin: self.pins[i].spec.name.clone(),
                signal: PinSignal::digital(level, at),
            });
        }
        // ADR-009 D5 (milestone P2): the `#oe` outputs, each pin's
        // PIN_CNF.DIR, from the write hooks of this advance (and those
        // carried from the last grant end).
        if self
            .pins
            .iter()
            .any(|p| p.spec.direction == PinDirection::OutputEnable)
        {
            self.read_hook_lines()?;
            for (edge_time, i, level) in self.oe_changes(t)? {
                if last_change[i].is_some_and(|x| edge_time <= x) {
                    return Err(EngineError::Protocol(format!(
                        "{}: two direction changes stamped in the same Renode slice ({edge_time}); \
                         the edge-stamp resolution is the quantum, lower --renode-quantum",
                        self.pins[i].spec.name
                    )));
                }
                last_change[i] = Some(edge_time);
                let pin = &mut self.pins[i];
                pin.level = level;
                pin.edge_time = edge_time;
                self.trace.push(Transition {
                    t: edge_time,
                    pin: pin.spec.name.clone(),
                    signal: PinSignal::digital(level, edge_time),
                });
            }
            // Emulation order is time order; GPIO edges and #oe merge.
            self.trace.sort_by_key(|tr| tr.t);
        }
        // ADR-008 D7: the `#smp` toggles of the acquisitions this advance
        // started (and those carried from the last grant end), one edge per
        // acquisition. A start stamped at the grant end itself is reported
        // 1 fs after it, in the next grant (lattice rules 1 and 3).
        if self.saadc.is_some() {
            let mut toggles = std::mem::take(&mut self.saadc.as_mut().expect("some").carried);
            if saadc_due {
                toggles.extend(self.poll_saadc()?);
            }
            let mut carried = Vec::new();
            for (edge_time, i) in toggles {
                if edge_time > t {
                    carried.push((edge_time, i));
                    continue;
                }
                if last_change[i].is_some_and(|x| edge_time <= x) {
                    return Err(EngineError::Protocol(format!(
                        "{}: two acquisitions start at {edge_time} or out of order",
                        self.pins[i].spec.name
                    )));
                }
                last_change[i] = Some(edge_time);
                let pin = &mut self.pins[i];
                let level = if pin.level == Level::High {
                    Level::Low
                } else {
                    Level::High
                };
                pin.level = level;
                pin.edge_time = edge_time;
                self.trace.push(Transition {
                    t: edge_time,
                    pin: pin.spec.name.clone(),
                    signal: PinSignal::digital(level, edge_time),
                });
            }
            self.saadc.as_mut().expect("some").carried = carried;
            // Emulation order is time order; GPIO edges and toggles merge.
            self.trace.sort_by_key(|tr| tr.t);
        }
        // ADR-009 D4 (milestone P3): the CPU state outputs of this advance
        // (and those carried from the last grant end), each at its exact
        // instant; one past the grant end belongs to the next grant.
        if self.state.is_some() {
            let mut list = std::mem::take(&mut self.state.as_mut().expect("some").carried);
            // `#run` (index 0): every advance (the SYNC read).
            let run = self
                .pins
                .iter()
                .any(|p| p.spec.direction == PinDirection::State && p.spec.index == 0);
            if state_due || run {
                list.extend(self.poll_state()?);
            }
            let mut carried = Vec::new();
            for (edge_time, i, level) in list {
                if edge_time > t {
                    carried.push((edge_time, i, level));
                    continue;
                }
                let pin = &mut self.pins[i];
                if level == pin.level {
                    continue; // not a change
                }
                if last_change[i].is_some_and(|x| edge_time <= x) {
                    return Err(EngineError::Protocol(format!(
                        "{}: two state changes at {edge_time} or out of order",
                        pin.spec.name
                    )));
                }
                last_change[i] = Some(edge_time);
                pin.level = level;
                pin.gpio_level = level;
                pin.edge_time = edge_time;
                self.trace.push(Transition {
                    t: edge_time,
                    pin: pin.spec.name.clone(),
                    signal: PinSignal::digital(level, edge_time),
                });
            }
            self.state.as_mut().expect("some").carried = carried;
            // Emulation order is time order; GPIO edges and states merge.
            self.trace.sort_by_key(|tr| tr.t);
        }
        if uart_due {
            self.poll_uart()?;
        }
        self.logs.sort_by_key(|r| r.t);
        self.now = t;
        if check {
            self.verify_pins()?;
            self.verifications += 1;
        }
        Ok(())
    }

    fn apply_inner(&mut self, inputs: &PinSignals) -> Result<(), EngineError> {
        for (name, sig) in inputs {
            // A snapshot: a digital value takes effect at its edge_time, an
            // ADC value (which carries no time) at once.
            let t = match sig {
                PinSignal::Digital { edge_time, .. } => *edge_time,
                PinSignal::Analog { .. } => self.now,
            };
            self.apply_one(name, sig, t)?;
        }
        Ok(())
    }

    /// Apply one input value that holds from `t` on.
    fn apply_one(&mut self, name: &str, sig: &PinSignal, t: Time) -> Result<(), EngineError> {
        let i = self
            .pin_index(name)
            .filter(|i| {
                matches!(
                    self.pins[*i].spec.direction,
                    PinDirection::Input | PinDirection::Adc
                )
            })
            .ok_or_else(|| {
                EngineError::Protocol(format!("{} has no input pin {name:?}", self.name))
            })?;
        let value = match (self.pins[i].spec.direction, sig) {
            (PinDirection::Input, PinSignal::Digital { level, .. }) => {
                if self.pins[i].scheduled == Some(*level) {
                    return Ok(()); // a snapshot already applied or queued: no-op
                }
                self.pins[i].scheduled = Some(*level);
                InputValue::Level(*level)
            }
            (PinDirection::Adc, PinSignal::Analog { volts }) => {
                // The producer delivers whole microvolts in [0, vref]
                // (ADR-003 D6); the host port takes them as a u32.
                if !volts.is_finite() || *volts < 0.0 || *volts > f64::from(u32::MAX) / 1e6 {
                    return Err(EngineError::Protocol(format!(
                        "{}.{name}: ADC value {volts} V is out of range",
                        self.name
                    )));
                }
                let uv = (volts * 1e6).round() as u32;
                if self.pins[i].scheduled_uv == Some(uv) {
                    return Ok(());
                }
                self.pins[i].scheduled_uv = Some(uv);
                // A timed input from `t` on (a lattice point, or `now` for a
                // snapshot): samples strictly after it read it. Every ADC
                // input is timed (ADR-015 D9 removed the stock path).
                let at = t.max(self.now);
                let t_ns = at.as_fs().div_ceil(FS_PER_NS);
                self.adc_batch.push((t_ns, i, uv));
                self.input_applied = true;
                return Ok(());
            }
            (PinDirection::Input, PinSignal::Analog { .. }) => {
                return Err(EngineError::Protocol(format!(
                    "{}.{name}: an analog value on a digital input needs a DigitalIn \
                     threshold in the producer",
                    self.name
                )))
            }
            _ => {
                return Err(EngineError::Protocol(format!(
                    "{}.{name}: an ADC input takes analog values (adc_in), got {sig:?}",
                    self.name
                )))
            }
        };
        // ADR-003 D2: Renode observes an input at its next sync point, so a
        // transition at `t` takes effect at ceil_L(t), never earlier. One
        // already in the past (delivered at a boundary) takes effect now.
        let at_ns = ceil_lattice_ns(t.max(self.now), self.quantum_ns);
        if at_ns <= self.renode_ns {
            self.set_input(i, value)?;
        } else {
            let k = self.pending.partition_point(|p| p.at_ns <= at_ns);
            self.pending.insert(
                k,
                PendingInput {
                    at_ns,
                    pin: i,
                    value,
                },
            );
        }
        Ok(())
    }

    /// Write the queued timed ADC inputs to the model's host port: one
    /// batch (a header and three words per entry), in `SYSTEM_BUS` writes of
    /// at most [`PORT_BATCH_WORDS`] words. Changes nothing in Renode but the
    /// model's input lists (ADR-005 D5.1).
    fn flush_adc_batch(&mut self) -> Result<(), EngineError> {
        if self.adc_batch.is_empty() {
            return Ok(());
        }
        let batch = std::mem::take(&mut self.adc_batch);
        for chunk in batch.chunks(0xFFFF) {
            let mut words = Vec::with_capacity(1 + 3 * chunk.len());
            words.push(0xBA7C_0000 | chunk.len() as u32);
            for &(t_ns, i, uv) in chunk {
                let ch = u32::try_from(self.pins[i].spec.index).unwrap_or(u32::MAX) & 0xFF;
                if t_ns >> 48 != 0 {
                    return Err(EngineError::Protocol(format!(
                        "timed ADC input at {t_ns} ns: beyond the host port's 48-bit time"
                    )));
                }
                words.push(t_ns as u32);
                words.push(((t_ns >> 32) as u32) | (ch << 16));
                words.push(uv);
            }
            let id = self.sysbus_id()?;
            for w in words.chunks(PORT_BATCH_WORDS) {
                self.client
                    .sysbus_write_u32s(id, BB_ADC_PORT_ADDRESS + PORT_BATCH, w)
                    .map_err(proto)?;
            }
        }
        for &(_, i, uv) in &batch {
            self.pins[i].applied_uv = Some(uv);
        }
        Ok(())
    }

    /// ADR-003 D3: every transition of the trace at its own time (digital:
    /// its `edge_time`, which equals `t`; ADC: `t`, a lattice point), so an
    /// ADC push inside the coming grant is set while Renode is paused on its
    /// lattice point (D6). The default would apply a snapshot, and an
    /// `Analog` value in a snapshot carries no time.
    fn apply_trace_inner(
        &mut self,
        base: &PinSignals,
        trace: &[Transition],
    ) -> Result<(), EngineError> {
        self.apply_inner(base)?;
        for tr in trace {
            self.apply_one(&tr.pin, &tr.signal, tr.t)?;
        }
        Ok(())
    }
}

/// Lattice +1 fs rule (ADR-003 D2) for a Renode stamp `stamp_ns` and lattice
/// `quantum_ns`: a stamp on a lattice point is reported 1 fs after it, any
/// other stamp (a timer-driven sync point) exactly.
fn lattice_edge_time(stamp_ns: u64, quantum_ns: u64) -> Time {
    let t = Time::from_ns(stamp_ns);
    if stamp_ns.is_multiple_of(quantum_ns) {
        t + Time::from_fs(1)
    } else {
        t
    }
}

/// One UART line as an `info` log record (ADR-008 D8) at `t_ns`, the
/// virtual time of the byte that ended it.
fn uart_record(uart: usize, line: &[u8], t_ns: u64) -> bbcore::LogRecord {
    let mut text = String::with_capacity(line.len());
    for &b in line {
        if (0x20..0x7F).contains(&b) {
            text.push(char::from(b));
        } else {
            text.push_str(&format!("\\x{b:02x}"));
        }
    }
    bbcore::LogRecord {
        t: Time::from_ns(t_ns),
        level: bbcore::LogLevel::Info,
        msg: format!("uart{uart}: {text}"),
    }
}

/// `ceil_L(t)` in ns: the first lattice point at or after `t`.
fn ceil_lattice_ns(t: Time, quantum_ns: u64) -> u64 {
    let l = quantum_ns * FS_PER_NS;
    t.as_fs().div_ceil(l) * quantum_ns
}

impl Drop for RenodeEngine {
    fn drop(&mut self) {
        // ADR-003 Amendment 13: a held chunk still in flight here means the
        // run ended early (an error here or in another engine, whose run
        // never reaches `end_of_run`). Closing the connection would let
        // Renode run past the latest grant and then deadlock it, so Renode
        // is killed (never the graceful JIT-gather path) and its workdir
        // kept.
        let held_in_flight = self
            .held
            .as_ref()
            .is_some_and(|h| h.in_flight_end.is_some());
        // In process: Renode was left stopped (the librenode trial).
        let mut inproc_left = false;
        // ADR-008 Amendment 8: Renode dies before the proxy closes its stub
        // connection, so the stub's listener never accepts a client that
        // waited in its backlog. Then the debugger gets `W00` if it waits
        // for a stop reply. (A --gdb run never leases from the pool.)
        if let Some(mut g) = self.gdb.take() {
            if let Host::Child(c) = &mut self.host {
                let _ = c.kill();
                let _ = c.wait();
            }
            g.shutdown();
        }
        match &mut self.host {
            Host::Child(c) => {
                // A clean run that gathers the startup JIT profile stops
                // Renode gracefully so the runtime writes it (ADR-004
                // Amendment 6); every other child is killed.
                // Renode is signalled only once it has disposed of its
                // External Control client after the disconnect: a dispose
                // racing the client's own (`Disconnect`) is the class of
                // abort ADR-004 Amendment 9 found with the server's
                // restart. If that state does not come, Renode is killed and
                // the next run gathers again.
                let gather = self.jit.as_ref().is_some_and(|j| j.gather.is_some());
                if gather && !self.failed && !held_in_flight && !std::thread::panicking() {
                    self.client.close();
                    let closed = ec::wait_ec_closed(c.id(), JIT_GATHER_CLOSE_WAIT)
                        && matches!(c.try_wait(), Ok(None));
                    if closed {
                        terminate_gracefully(c, Duration::from_secs(5));
                    } else {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    if let Some(j) = &self.jit {
                        j.publish();
                    }
                } else {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
            Host::Lease(l) => {
                // Close External Control first: the manager clears the
                // process only after Renode has seen the disconnect
                // (ADR-004 Amendment 2). A failed engine or a panic
                // discards the process.
                self.client.close();
                let ok = !self.failed && !std::thread::panicking();
                if let Err(e) = l.end(ok) {
                    eprintln!("{}: {e}", self.name);
                }
            }
            Host::InProc(h) => {
                // The librenode trial: quit Renode when it is idle; with a
                // held chunk in flight, a request open or the transport
                // broken, leave it stopped (its host thread parked), the
                // in-process counterpart of killing it, and keep the
                // workdir.
                self.client.close();
                let panicking = std::thread::panicking();
                let quiet = !held_in_flight && !panicking && h.idle();
                let quit = quiet && h.shutdown().is_ok();
                if !quit {
                    let why = h.broken().unwrap_or_else(|| {
                        if held_in_flight {
                            "a held chunk in flight".to_string()
                        } else if panicking {
                            "a panic".to_string()
                        } else {
                            "Renode busy".to_string()
                        }
                    });
                    h.abandon(&why);
                    inproc_left = true;
                    eprintln!(
                        "{}: Renode left stopped in this process with {why} (no kill in \
                         process; ADR-003 Amendment 13)",
                        self.name
                    );
                }
            }
        }
        // ADR-003 Amendment 13: the renode.log check's copy, once Renode
        // has stopped.
        if let Some(dir) = &self.log_copy {
            let file: String = self
                .name
                .chars()
                .map(|c| if matches!(c, '/' | '\\') { '_' } else { c })
                .collect();
            let dst = dir.join(format!("{file}.renode.log"));
            if let Err(e) = std::fs::create_dir_all(dir)
                .and_then(|()| std::fs::copy(self.workdir.join("renode.log"), &dst))
            {
                eprintln!(
                    "{}: copy of renode.log to {}: {e}",
                    self.name,
                    dst.display()
                );
            }
        }
        if self.failed || held_in_flight || inproc_left {
            if held_in_flight && !self.failed && !inproc_left {
                eprintln!(
                    "{}: Renode killed with a held chunk in flight (ADR-003 Amendment 13)",
                    self.name
                );
            }
            eprintln!(
                "{}: Renode workdir kept for diagnosis: {}",
                self.name,
                self.workdir.display()
            );
        } else {
            let _ = std::fs::remove_dir_all(&self.workdir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ADR-017 D4: the pending edges are the engine's own conversion of the
    /// mirrored events: `lattice_edge_time` (a stamp on a lattice point is
    /// reported 1 fs after it), then `arbitrate` per pin from the grant
    /// start's GPIO levels and PWM ownership. Carried and buffered events
    /// come first; a re-write is not a change; two changes at one instant
    /// cancel; a PWM-owned pin shows no GPIO change; the UART, SAADC, PWM
    /// and state descriptors, unknown descriptors and a stamp at the grant
    /// end (lattice rule 3) are skipped.
    #[test]
    fn pending_edges_follow_the_engine_conversion() {
        let ev = |descriptor, time_ns, state| protocol::GpioEvent {
            descriptor,
            time_ns,
            state,
        };
        let (lo, hi) = (Level::Low, Level::High);
        let mut v = CpuInspect::default();
        v.reset(
            (100_000, 130_000),
            [(lo, false), (hi, false), (lo, true), (lo, false)].into_iter(),
            &[ev(0, 100_000, true)],
            &[ev(3, 100_000, true)],
        );
        v.events.extend([
            ev(1, 101_234, true),
            ev(UART_EVENT_DESC, 102_000, true),
            ev(SAADC_EVENT_DESC, 102_000, true),
            ev(PWM_EVENT_DESC, 102_000, true),
            ev(STATE_EVENT_DESC, 102_000, true),
            ev(2, 103_000, true),
            ev(9, 104_000, true),
            ev(-1, 104_000, true),
            ev(1, 110_000, false),
            ev(3, 115_500, false),
            ev(3, 115_500, true),
            ev(0, 120_001, false),
            ev(1, 130_000, true),
        ]);
        let at = |ns: u64, fs: u64| Time::from_ns(ns) + Time::from_fs(fs);
        assert_eq!(
            pending_edges(&v, 10_000),
            [
                PendingEdge {
                    pin: 0,
                    t: at(100_000, 1),
                    level: hi
                },
                PendingEdge {
                    pin: 3,
                    t: at(100_000, 1),
                    level: hi
                },
                PendingEdge {
                    pin: 1,
                    t: at(110_000, 1),
                    level: lo
                },
                PendingEdge {
                    pin: 0,
                    t: at(120_001, 0),
                    level: lo
                },
            ]
        );
        // The same events with the lattice at 1 us: 101_234 ns is no
        // lattice point either, 120_001 ns neither.
        assert_eq!(pending_edges(&v, 1_000)[2].t, at(110_000, 1));
        // A pin released by its PWM channel at the grant start shows its
        // GPIO changes again.
        let mut free = v.clone();
        free.start_pwm_owned[2] = false;
        assert!(pending_edges(&free, 10_000).contains(&PendingEdge {
            pin: 2,
            t: at(103_000, 0),
            level: hi
        }));
        // Nothing before the first advance.
        assert!(pending_edges(&CpuInspect::default(), 10_000).is_empty());
        // The reset starts over: a new grant, new start levels, the new
        // carried and buffered events only, and `seq` moved on.
        let seq = v.seq;
        v.reset((130_000, 140_000), [(hi, false)].into_iter(), &[], &[]);
        assert_eq!(
            (v.grant_ns, v.start_levels.len(), v.events.len(), v.seq),
            (Some((130_000, 140_000)), 1, 0, seq + 1)
        );
    }

    #[test]
    fn stm32_pin_names() {
        let p = PinSpec::stm32("PA5", PinDirection::Output).unwrap();
        assert_eq!((p.gpio.as_str(), p.index), ("gpioPortA", 5));
        let p = PinSpec::stm32("PC13", PinDirection::Input).unwrap();
        assert_eq!((p.gpio.as_str(), p.index), ("gpioPortC", 13));
        assert!(PinSpec::stm32("PA16", PinDirection::Output).is_err());
        assert!(PinSpec::stm32("A5", PinDirection::Output).is_err());
    }

    /// ADR-008 D2: P0.00-P0.31 and P1.00-P1.15 map to gpio0/gpio1; P1.16
    /// and above are refused although Renode models 32 P1 pins.
    #[test]
    fn nrf_pin_names() {
        let p = PinSpec::nrf("P0.13", PinDirection::Output).unwrap();
        assert_eq!(
            (p.gpio.as_str(), p.index, p.name.as_str()),
            ("gpio0", 13, "P0.13")
        );
        let p = PinSpec::nrf("P0.06", PinDirection::Input).unwrap();
        assert_eq!((p.gpio.as_str(), p.index), ("gpio0", 6));
        let p = PinSpec::nrf("P1.15", PinDirection::Input).unwrap();
        assert_eq!((p.gpio.as_str(), p.index), ("gpio1", 15));
        assert_eq!(nrf_pin("P0.00"), Some((0, 0)));
        assert_eq!(nrf_pin("P0.31"), Some((0, 31)));
        for bad in [
            "P0.32", "P1.16", "P1.31", "P2.00", "P0.", "P0.123", "P0.1a", "PA5", "P013", "p0.13",
        ] {
            assert!(PinSpec::nrf(bad, PinDirection::Output).is_err(), "{bad}");
        }
        assert_eq!(nrf_pin_cnf_address(0, 0), 0x5000_0700);
        assert_eq!(nrf_pin_cnf_address(0, 13), 0x5000_0734);
        assert_eq!(nrf_pin_cnf_address(1, 15), 0x5000_0A3C);
    }

    /// ADR-008 D4: the PIN_CNF checks, one case per rule.
    #[test]
    fn pin_cnf_checks() {
        use bbcore::LogLevel;
        let out = |drive| PinCnfAudit {
            pin: "P0.13".into(),
            expect: PinCnfExpect::DigitalOut { drive },
        };
        let input = PinCnfAudit {
            pin: "P0.11".into(),
            expect: PinCnfExpect::DigitalIn,
        };
        let unbound = PinCnfAudit {
            pin: "P0.20".into(),
            expect: PinCnfExpect::Unbound,
        };
        let cnf = |output: bool, drive: u32| u32::from(output) | (drive << 8);
        let level = |a: &PinCnfAudit, c| pin_cnf_check("U1", a, c).map(|f| f.level);
        // Agreement.
        assert_eq!(level(&out(None), cnf(true, 3)), None);
        assert_eq!(level(&out(Some(NrfDrive::S0S1)), cnf(true, 0)), None);
        assert_eq!(level(&input, cnf(false, 0)), None);
        assert_eq!(level(&input, cnf(false, 3)), None);
        assert_eq!(level(&unbound, cnf(false, 0)), None);
        // DIR against the model.
        assert_eq!(level(&out(None), cnf(false, 0)), Some(LogLevel::Warn));
        assert_eq!(level(&input, cnf(true, 0)), Some(LogLevel::Warn));
        // DRIVE against the set; open drain against digital_out.
        let f = pin_cnf_check("U1", &out(Some(NrfDrive::S0S1)), cnf(true, 3)).unwrap();
        assert_eq!(f.level, LogLevel::Warn);
        assert_eq!(
            f.msg,
            "PIN_CNF audit: U1.P0.13 is bound with drive S0S1 but the firmware configured \
             PIN_CNF[13] = 0x00000301 (output, drive H0H1)"
        );
        for open in [4, 5, 6, 7] {
            assert_eq!(level(&out(None), cnf(true, open)), Some(LogLevel::Error));
            assert_eq!(
                level(&out(Some(NrfDrive::S0S1)), cnf(true, open)),
                Some(LogLevel::Error)
            );
        }
        // An unbound output on an analog-scope net.
        assert_eq!(level(&unbound, cnf(true, 0)), Some(LogLevel::Warn));
        assert_eq!("H0H1".parse::<NrfDrive>(), Ok(NrfDrive::H0H1));
        assert!("H1H1".parse::<NrfDrive>().is_err());
        assert_eq!(NrfDrive::of_pin_cnf(0x0000_0603), NrfDrive::S0D1);
    }

    #[test]
    fn seconds_string_is_exact() {
        assert_eq!(ns_to_seconds_str(10_000), "0.000010000");
        assert_eq!(ns_to_seconds_str(1_500_000_001), "1.500000001");
    }

    #[test]
    fn lattice_rule_and_ceil() {
        // Lattice 10 us: a stamp on a lattice point is reported +1 fs.
        assert_eq!(
            lattice_edge_time(50_000_000, 10_000),
            Time::from_ms(50) + Time::from_fs(1)
        );
        // A timer-driven sync off the lattice is exact.
        assert_eq!(
            lattice_edge_time(299_999_930, 10_000),
            Time::from_ns(299_999_930)
        );
        assert_eq!(ceil_lattice_ns(Time::from_ps(123_456_789), 10_000), 130_000);
        assert_eq!(ceil_lattice_ns(Time::from_us(120), 10_000), 120_000);
        assert_eq!(
            ceil_lattice_ns(Time::from_us(120) + Time::from_fs(1), 10_000),
            130_000
        );
        assert_eq!(ceil_lattice_ns(Time::ZERO, 10_000), 0);
    }

    #[test]
    fn lookahead_promise_needs_every_condition() {
        let quiet = LookaheadStatus::ARMED
            | LookaheadStatus::SELF_TEST_OK
            | LookaheadStatus::IN_WFI
            | LookaheadStatus::HAS_LIMIT;
        let words = |status: u32, limit: u64, clock: u64| {
            vec![
                status,
                limit as u32,
                (limit >> 32) as u32,
                clock as u32,
                (clock >> 32) as u32,
                7,
                u32::MAX,
                u32::MAX,
            ]
        };
        let st = LookaheadStatus::from_words(50_000, &words(quiet, 49_950_000, 50_000)).unwrap();
        assert_eq!(st.promise_ns(), Some(50_000_000));
        assert_eq!((st.wfi_exits, st.first_exit_ns), (7, None));
        for veto in [
            LookaheadStatus::NVIC_PENDING,
            LookaheadStatus::ACTION_QUEUED,
            LookaheadStatus::HALTED,
        ] {
            let st = LookaheadStatus::from_words(50_000, &words(quiet | veto, 10, 50_000)).unwrap();
            assert_eq!(st.promise_ns(), None, "veto {veto:#x}");
        }
        for need in [
            LookaheadStatus::ARMED,
            LookaheadStatus::SELF_TEST_OK,
            LookaheadStatus::IN_WFI,
            LookaheadStatus::HAS_LIMIT,
        ] {
            let st =
                LookaheadStatus::from_words(50_000, &words(quiet & !need, 10, 50_000)).unwrap();
            assert_eq!(st.promise_ns(), None, "missing {need:#x}");
        }
        // The clock source must agree with Renode's time.
        let st = LookaheadStatus::from_words(50_000, &words(quiet, 10, 49_999)).unwrap();
        assert_eq!(st.promise_ns(), None);
        // No limit.
        let st = LookaheadStatus::from_words(0, &words(quiet, u64::MAX, 0)).unwrap();
        assert_eq!(st.promise_ns(), None);
        // A latched exit and the self-test reasons.
        let mut w = words(LookaheadStatus::ARMED | (0x20 << 16), 0, 0);
        w[6] = 123;
        w[7] = 0;
        let st = LookaheadStatus::from_words(0, &w).unwrap();
        assert_eq!(
            (st.self_test_failures(), st.first_exit_ns),
            (0x20, Some(123))
        );
        assert!(LookaheadStatus::from_words(0, &w[..7]).is_err());
    }

    /// ADR-008 D6 (M1): a promise past `Time`'s range is clamped, never a
    /// "Time overflow" panic; promises in range are exact.
    #[test]
    fn promise_is_clamped_to_time_range() {
        assert_eq!(MAX_PROMISE_NS, 18_446_744_073_709);
        let clamped = Time::from_ns(MAX_PROMISE_NS);
        assert_eq!(promise_time(u64::MAX), clamped);
        assert_eq!(promise_time(MAX_PROMISE_NS + 1), clamped);
        assert_eq!(promise_time(MAX_PROMISE_NS), clamped);
        assert!(Time::MAX.as_fs() - clamped.as_fs() < FS_PER_NS);
        assert_eq!(promise_time(50_000_000), Time::from_ms(50));
        assert_eq!(promise_time(0), Time::ZERO);
        // A snapshot whose clock limit is past Time's range (an nRF TIMER
        // after its compare counts on without wrapping): the promise is
        // valid in ns and clamped as a Time.
        let quiet = LookaheadStatus::ARMED
            | LookaheadStatus::SELF_TEST_OK
            | LookaheadStatus::IN_WFI
            | LookaheadStatus::HAS_LIMIT;
        let limit: u64 = 20_000_000_000_000; // 20 000 s
        let clock: u64 = 1_000_000;
        let w = [
            quiet,
            limit as u32,
            (limit >> 32) as u32,
            clock as u32,
            (clock >> 32) as u32,
            0,
            u32::MAX,
            u32::MAX,
        ];
        let st = LookaheadStatus::from_words(clock, &w).unwrap();
        assert_eq!(st.promise_ns(), Some(limit + clock));
        assert_eq!(promise_time(st.promise_ns().unwrap()), clamped);
    }

    #[test]
    fn plugin_cache_key_depends_on_source_and_renode() {
        let a = fnv1a64(&[b"src", b"/opt/renode-1.17.0/renode"]);
        assert_eq!(a, fnv1a64(&[b"src", b"/opt/renode-1.17.0/renode"]));
        assert_ne!(a, fnv1a64(&[b"src2", b"/opt/renode-1.17.0/renode"]));
        assert_ne!(a, fnv1a64(&[b"src", b"/opt/renode-1.18.0/renode"]));
        assert_ne!(fnv1a64(&[b"ab", b"c"]), fnv1a64(&[b"a", b"bc"]));
    }

    /// The librenode trial: the in-process plugin loader raises where the
    /// child's exits (an exit would end bb's own process), and differs from
    /// it in exactly that.
    #[test]
    fn plugin_loader_in_process_raises_instead_of_exiting() {
        let srcs = vec!["/w/bb_lookahead.cs".to_string()];
        let tcp = plugin_loader_py(&srcs, "/c/bb_plugins-0.dll", "/w/bb_plugins.err");
        assert!(tcp.contains("    System.Environment.Exit(3)\n"));
        assert!(!tcp.contains("BbFail"));
        let inproc = plugin_loader_inproc_py(&srcs, "/c/bb_plugins-0.dll", "/w/bb_plugins.err");
        assert!(!inproc.contains("Environment.Exit"), "{inproc}");
        assert!(inproc.contains("class BbFail(Exception):\n    pass\ndef bb_fail(msg):\n"));
        assert!(inproc.contains("    f.close()\n    raise BbFail(msg)\n"));
        assert!(inproc
            .contains("except BbFail:\n    raise\nexcept Exception as e:\n    bb_fail(\"loading"));
        assert_eq!(inproc.lines().count(), tcp.lines().count() + 4);
        let undo = inproc
            .replace("class BbFail(Exception):\n    pass\n", "")
            .replace("raise BbFail(msg)", "System.Environment.Exit(3)")
            .replace("except BbFail:\n    raise\n", "");
        assert_eq!(undo, tcp);
    }

    #[test]
    fn monitor_paths_reject_separators() {
        assert!(monitor_path(Path::new("/a b/c.elf")).is_err());
        assert!(monitor_path(Path::new("/a;b")).is_err());
        assert_eq!(monitor_path(Path::new("/a/b.elf")).unwrap(), "/a/b.elf");
    }

    /// ADR-008 Amendment 9: the pin-ring entry layout of `bb_nrf52_pwm.cs`
    /// (`Record`) and the lattice +1 fs rule on its exact times.
    #[test]
    fn pwm_ring_entries_decode() {
        // t = 0x1_2345_6789 hns, level 1, kind 1 (connect), channel 2,
        // instance 0, PSEL P0.26 (26).
        let t_hns: u64 = 0x1_2345_6789;
        let lo = t_hns as u32;
        let hi = (t_hns >> 32) as u32 | 1 << 16 | 1 << 17 | 2 << 19 | 26 << 24;
        let e = PwmEntry::decode(lo, hi);
        assert_eq!(e.t_hns, t_hns);
        assert_eq!(e.level, Level::High);
        assert_eq!(e.change(), Some(PinChange::PwmConnect(Level::High)));
        assert_eq!((e.channel, e.instance, e.pin), (2, 0, 26));
        // P1.15 is 32 + 15; kind 2 releases; kind 3 is unknown.
        let r = PwmEntry::decode(0, 2 << 17 | 3 << 21 | 47 << 24);
        assert_eq!(
            (r.change(), r.instance, r.pin),
            (Some(PinChange::PwmRelease), 3, 47)
        );
        assert_eq!(PwmEntry::decode(0, 3 << 17).change(), None);
        // 20 001 hns = 10 000.5 ns exactly; 20 000 hns = 10 us, a lattice
        // point of a 10 us lattice, is reported 1 fs after it.
        let at = |hns: u64| PwmEntry::decode(hns as u32, 0).time(10_000);
        assert_eq!(at(20_001), Time::from_fs(10_000_500_000));
        assert_eq!(at(20_000_000), Time::from_us(10_000) + Time::from_fs(1));
        assert_eq!(at(20_000), Time::from_us(10) + Time::from_fs(1));
    }

    /// ADR-008 Amendment 9: a PWM channel's level shows while it drives the
    /// pin, the GPIO's otherwise; a release shows the GPIO's level at that
    /// instant; two changes at one instant that return cancel.
    #[test]
    fn pwm_and_gpio_arbitration() {
        use Level::{High, Low};
        use PinChange::*;
        let t = Time::from_ns;
        let (mut gpio, mut owned) = (Low, false);
        let list = [
            (t(100), 0, Gpio(High)),      // GPIO high: shows
            (t(200), 1, PwmConnect(Low)), // PWM takes the pin low
            (t(300), 2, Gpio(Low)),       // hidden: the PWM drives
            (t(400), 3, PwmLevel(High)),  // shows
            (t(500), 4, PwmLevel(Low)),   // shows
            (t(600), 5, Gpio(High)),      // hidden
            (t(700), 6, PwmRelease),      // the GPIO's level: High
            (t(800), 7, Gpio(Low)),       // shows again
        ];
        let out = arbitrate(Low, &mut gpio, &mut owned, &list);
        assert_eq!(
            out,
            vec![
                (t(100), 0, High),
                (t(200), 1, Low),
                (t(400), 3, High),
                (t(500), 4, Low),
                (t(700), 6, High),
                (t(800), 7, Low),
            ]
        );
        assert_eq!((gpio, owned), (Low, false));
        // A connect at the GPIO's own level is no change; a release to the
        // same level neither.
        let (mut gpio, mut owned) = (High, false);
        let out = arbitrate(
            High,
            &mut gpio,
            &mut owned,
            &[(t(10), 0, PwmConnect(High)), (t(20), 1, PwmRelease)],
        );
        assert!(out.is_empty());
        assert!(!owned);
        // Two changes at one instant that return to the level before cancel;
        // the pin stays owned.
        let (mut gpio, mut owned) = (Low, true);
        let out = arbitrate(
            Low,
            &mut gpio,
            &mut owned,
            &[
                (t(10), 0, PwmLevel(High)),
                (t(10), 1, PwmLevel(Low)),
                (t(30), 2, PwmLevel(High)),
            ],
        );
        assert_eq!(out, vec![(t(30), 2, High)]);
        assert!(owned);
    }
}
