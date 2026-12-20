//! The in-process Renode transport (the librenode trial, branch
//! `p2/librenode`; never merged, never pushed).
//!
//! Renode 1.17.1's portable package ships `librenode.so`
//! (`platform-lib/linux-x64`), a DNNE C ABI over Renode itself, with an
//! in-process External Control endpoint: `renode_external_control_open`,
//! `_request`, `_respond` and `_close` (1.17.1
//! `tools/NativeInterface/csharp/InProcessExternalControl.cs`,
//! `NativeExports.ExternalControl.cs`). With [`Transport::Inproc`] the
//! engine runs Renode inside `bb`'s own process through it, instead of a
//! Renode child connected over TCP. Everything above the
//! [`crate::protocol::Client`]'s framing is the same code on both
//! transports: every request, answer, hold and GPIO event.
//!
//! Selected by `bb run --renode-transport inproc` (hidden from `bb run`'s
//! usage, so the docs site is unchanged) or, without the option, by
//! [`TRANSPORT_ENV`]. Only the CLI reads the variable;
//! [`crate::RenodeConfig`]'s constructors set [`Transport::Tcp`].
//!
//! # The cut
//!
//! A librenode message is the envelope's payload alone (`u16 command, u8
//! type, data`, no id, no size). The [`Wire`] keeps the ids: a client
//! request carries the client's id, a Renode request gets a synthetic id
//! `0x8000 | n`, and the engine echoes it in its answer.
//!
//! One Renode host thread, T0 (`bb-renode-host`), makes every call into
//! librenode that is not an answer to a Renode request raised on another
//! thread: `renode_init`, the session's `include`, the endpoint's open,
//! every client request (a `RUN_FOR` included, whose master loop then runs
//! on T0, so T0 is the sync-phase thread inside it), the close and the
//! `quit`. It mirrors Renode's TCP default-handler thread, which executes
//! bb's requests and serves the nested ones inside a hold
//! (`CommunicationHandler.HandleRequestsUntilResponse`), so the requests bb
//! makes while Renode is paused or held run on the same kind of thread as
//! over TCP (`GPIOPort.SetInput` decides from exactly that whether an input
//! applies at once).
//!
//! A Renode request (a hold, a GPIO event) reaches the request handler on
//! the Renode thread that raised it: a hold on T0, an event from the CPU
//! thread in `SynchronizedTimers`. The handler registers it as open, hands
//! it to the engine and waits for its answer, serving the client requests
//! nested in it when it runs on T0.
//!
//! **Routing at send time** ([`Wire`]): an answer goes to the inbox of the
//! open Renode request it answers, which it closes at once (so a second
//! answer finds none); a client request goes to T0's inbox, and is refused
//! when the innermost open Renode request belongs to another thread (TCP
//! would deadlock there) or when a client request is in progress with no
//! Renode request open. Each non-T0 Renode request has its own inbox, and
//! T0 reads only its own. A wrong or extra answer, or two Renode requests
//! open on two threads at once, breaks the transport: the run fails
//! instead of being reordered.
//!
//! The order the engine sees is the emulation's: the engine is
//! synchronous, every Renode request blocks its thread until answered (on
//! both transports), and the sync phase runs only after every slave has
//! reported back for the quantum, so at most one Renode request is open
//! across threads (read: 1.17.1 `TimeSourceBase.cs`; the router's check is
//! the backstop).
//!
//! # Process-wide effects
//!
//! - **One runtime per process.** librenode starts one .NET runtime, which
//!   cannot be started again: a second in-process engine in one process is
//!   refused.
//! - **Loading.** `libstdc++.so.6` (librenode imports it without declaring
//!   it), then librenode by absolute path, at run time (`libloading`): bb
//!   has no link-time dependency on it, and a TCP run never maps it or
//!   CoreCLR. Renode older than 1.17.1 (by its `Renode.deps.json`) and a
//!   missing library are refused before anything is loaded ([`precheck`]).
//! - **Working directory.** Renode's monitor sets the process's working
//!   directory to the Renode root once, in its constructor, inside
//!   `renode_init`, after taking the directory it starts in as its first
//!   path prefix. T0 changes to the run's workdir just before
//!   `renode_init` (the directory a Renode child starts in) and back to
//!   bb's right after it, so the session runs with bb's working directory
//!   (over TCP it runs with the Renode root's); every path bb gives Renode
//!   is absolute.
//! - **Signals.** ngspice must be initialised before librenode
//!   (`bb_analog_ngspice::init_library`): `ngSpice_Init` re-installs
//!   SIGSEGV with `signal()`, which drops CoreCLR's `SA_SIGINFO`, and a
//!   managed fault then kills the process. [`check_fault_handlers`]
//!   requires CoreCLR's fault handlers intact. SIGINT, SIGTERM, SIGHUP,
//!   SIGQUIT and SIGPIPE get bb's prior actions back after `renode_init`.
//! - **stdout.** fd 1 is pointed at the run's `renode.log` only around
//!   `renode_init`, with Rust's stdout lock held: .NET duplicates fd 1 when
//!   it builds `Console.Out` there (Renode's console log backend), so every
//!   later Renode log line goes to `renode.log` in the console's plain
//!   format, as over TCP, and bb's stdout stays clean. The session's
//!   monitor output (which a Renode child writes to its console) is
//!   appended to `renode.log` after the session. Renode's `Console.Error`
//!   (its exceptions) is bb's stderr in process, where over TCP it is in
//!   `renode.log`, so a `renode.log` comparison cannot see it.
//! - **.NET.** `DOTNET_TieredPGO=0` as for a child ([`prepare_env`]);
//!   server GC as Renode's runtime configuration says; no JIT startup
//!   profile (gathering one needs a graceful shutdown of a separate
//!   process).
//! - **Renode's own exits.** Any Renode-side process exit or crash ends
//!   bb's process with it: an unhandled .NET exception on any Renode
//!   thread aborts the runtime, and a `System.Environment.Exit` exits bb
//!   with Renode's status, with no bb error, no flushed outputs and no
//!   workdir handling. The plugin loader, which exits a Renode child on a
//!   failure, raises instead in process, so its failure fails the session
//!   and reaches the engine's error path.
//! - **No reconnect.** The in-process endpoint has no socket and no
//!   receive thread, so Renode 1.17.0's per-message stack leak does not
//!   apply, and a reopened endpoint would drop the events of the hooks
//!   bound to the old one. Reconnects are 0 and registrations 1.
//! - **Exit.** With Renode idle the engine closes the endpoint, quits
//!   Renode and joins T0. With a held chunk in flight, or T0 busy or the
//!   transport broken, T0 is left parked where it is, so Renode never runs
//!   past the latest grant (the in-process counterpart of killing a Renode
//!   child), the workdir is kept, and the process exits around it.
//! - **Refused:** `--gdb` (Renode's stub would listen inside bb, and the
//!   proxy's rules need Renode as a separate process), a pool lease, the
//!   exposure test's `ec_hook`, a second engine. `BB_RENODE_EC_MESSAGES`
//!   is ignored.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::io::{self, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use crate::version;

/// How the engine reaches Renode.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Transport {
    /// A Renode child over External Control on TCP (bb's transport).
    #[default]
    Tcp,
    /// Renode inside bb's process through librenode (the trial; Renode
    /// 1.17.1 or later).
    Inproc,
}

impl Transport {
    /// The option's value as written.
    pub fn as_str(self) -> &'static str {
        match self {
            Transport::Tcp => "tcp",
            Transport::Inproc => "inproc",
        }
    }
}

impl std::fmt::Display for Transport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for Transport {
    type Err = String;
    fn from_str(s: &str) -> Result<Transport, String> {
        match s {
            "tcp" => Ok(Transport::Tcp),
            "inproc" => Ok(Transport::Inproc),
            _ => Err(format!("tcp or inproc, not '{s}'")),
        }
    }
}

/// `bb run`'s transport when `--renode-transport` is not given (read by the
/// CLI only).
pub const TRANSPORT_ENV: &str = "BB_RENODE_TRANSPORT";

/// Why `--gdb` is refused in process.
pub const GDB_REFUSAL: &str =
    "--gdb is not supported with --renode-transport inproc: Renode's GDB \
     stub would listen inside bb's process, and the proxy's rules need Renode as a separate \
     process (the engine kills Renode before the proxy closes its stub connection, ADR-008 \
     Amendment 8; the proxy's state reads go through the stub, gdb.rs)";

/// T0's stack: the session's IronPython and the plugins' compile run on it
/// (over TCP they run on Renode's main thread, 8 MiB).
const T0_STACK: usize = 16 << 20;

/// The monitor's output buffers for the session's `include`.
const EXEC_BUF: usize = 1 << 16;

/// The session's include writes its monitor text into an eater (see
/// `run_session`); the names live in the monitor's Python scope.
const SESSION_CAPTURE_ON: &str = "python \"from Antmicro.Renode.UserInterface import \
     CommandInteractionEater; bb_session_prev = monitor.Interaction; bb_session_text = \
     CommandInteractionEater(); monitor.Interaction = bb_session_text\"";
/// Restore the monitor's interaction, then hand the session's text back:
/// its output on stdout, its errors on stderr (the exec's two buffers).
const SESSION_CAPTURE_OFF: &str = "python \"import sys; monitor.Interaction = bb_session_prev; \
     sys.stdout.write(bb_session_text.GetContents()); \
     sys.stderr.write(bb_session_text.GetError())\"";

/// How long a clean shutdown waits for T0 to close the endpoint and quit.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(10);

/// Where librenode is in the install of `renode` (its launcher, resolved
/// through symlinks as the plugin and JIT caches do): always absolute
/// when the launcher is.
pub fn library_path(renode: &Path) -> PathBuf {
    let canon = crate::pool::canonical_renode(renode);
    canon
        .parent()
        .unwrap_or_else(|| Path::new("/"))
        .join("platform-lib/linux-x64/librenode.so")
}

/// The refusals that need nothing loaded: Renode 1.17.1 or later by its
/// `Renode.deps.json` (an unknown version is refused, where
/// [`version::resolve`] would assume 1.17.0), and librenode present.
/// Returns the library's path. The CLI runs it before any output is
/// written; [`crate::RenodeEngine::start`] runs it again.
pub fn precheck(name: &str, renode: &Path) -> Result<PathBuf, String> {
    let advice = "(bb run --renode-transport tcp)";
    match version::installed(renode) {
        Ok(v) if v >= version::V1_17_1 => {}
        Ok(v) => {
            return Err(format!(
                "{name}: the in-process Renode transport needs Renode {} or later (its librenode \
                 exports renode_external_control_*); {} is {v} {advice}",
                version::V1_17_1,
                renode.display()
            ))
        }
        Err(e) => {
            return Err(format!(
                "{name}: the in-process Renode transport needs Renode {} or later; the version of \
                 {} is not known ({e}) {advice}",
                version::V1_17_1,
                renode.display()
            ))
        }
    }
    let lib = library_path(renode);
    if !lib.is_file() {
        return Err(format!(
            "{name}: the in-process Renode transport: no librenode at {} (Renode's portable \
             package ships it in platform-lib/linux-x64) {advice}",
            lib.display()
        ));
    }
    match &*runtime() {
        RuntimeState::Unloaded => Ok(lib),
        s => Err(s.refusal(name)),
    }
}

/// `DOTNET_TieredPGO=0`, as a Renode child gets it (ADR-004 A1), unless
/// [`crate::STOCK_RUNTIME_ENV`] is `1`. Idempotent; call it while the
/// process is single-threaded (the CLI does, before any engine starts; the
/// engine calls it again before T0 exists).
pub fn prepare_env() {
    if crate::stock_runtime() {
        return;
    }
    if std::env::var_os("DOTNET_TieredPGO").as_deref() != Some(std::ffi::OsStr::new("0")) {
        std::env::set_var("DOTNET_TieredPGO", "0");
    }
}

/// The process-wide librenode runtime (one per process, never restarted).
#[derive(Clone, Debug)]
enum RuntimeState {
    Unloaded,
    /// An engine is loading or running it.
    Live,
    /// Quit cleanly.
    Quit,
    /// Left with a request in flight, T0 busy, or the transport broken.
    Abandoned(String),
    /// Loading failed before `renode_init`.
    Failed(String),
}

impl RuntimeState {
    fn refusal(&self, name: &str) -> String {
        match self {
            RuntimeState::Unloaded => String::new(),
            RuntimeState::Live => format!(
                "{name}: a second in-process Renode engine in one process is not supported (one \
                 librenode runtime per process)"
            ),
            RuntimeState::Quit => {
                format!("{name}: librenode's runtime cannot be started again in one process")
            }
            RuntimeState::Abandoned(why) => format!(
                "{name}: librenode's runtime cannot be started again in one process (it was left \
                 stopped: {why})"
            ),
            RuntimeState::Failed(e) => format!("{name}: librenode failed to load earlier: {e}"),
        }
    }
}

static RUNTIME: Mutex<RuntimeState> = Mutex::new(RuntimeState::Unloaded);

fn runtime() -> MutexGuard<'static, RuntimeState> {
    RUNTIME.lock().unwrap_or_else(|e| e.into_inner())
}

fn set_runtime(s: RuntimeState) {
    *runtime() = s;
}

/// Whether this process has a live librenode runtime.
pub fn runtime_live() -> bool {
    matches!(*runtime(), RuntimeState::Live)
}

/// The router of this process's runtime (there is at most one), set by
/// [`Host::spawn`]; read only by the test accessors below.
static ROUTER: OnceLock<&'static HostShared> = OnceLock::new();

/// Tests only: the Renode requests open now, outermost first, as (id,
/// thread id). Empty before the first engine.
#[doc(hidden)]
pub fn open_requests() -> Vec<(u16, i64)> {
    ROUTER.get().map_or_else(Vec::new, |r| {
        r.state().open.iter().map(|o| (o.id, o.tid)).collect()
    })
}

/// Tests only: Renode's host thread (T0), once it serves.
#[doc(hidden)]
pub fn host_thread() -> Option<i64> {
    ROUTER.get().and_then(|r| r.state().t0)
}

/// Tests only: the messages Renode's side has sent towards the engine so
/// far (frames and breakages, delivered or not).
#[doc(hidden)]
pub fn frames_to_engine() -> u64 {
    ROUTER.get().map_or(0, |r| r.sent.load(Ordering::SeqCst))
}

/// CoreCLR's fault handlers intact (call it after ngspice and librenode
/// are both initialised): SIGSEGV, SIGBUS, SIGILL and SIGFPE each with a
/// handler from `libcoreclr.so` and `SA_SIGINFO`, SIGSEGV also with
/// `SA_ONSTACK`. Otherwise a managed fault (a null reference in Renode)
/// would kill bb.
pub fn check_fault_handlers() -> Result<(), String> {
    if !runtime_live() {
        return Err("in process: no live librenode runtime to check".into());
    }
    for (sig, name) in [
        (libc::SIGSEGV, "SIGSEGV"),
        (libc::SIGBUS, "SIGBUS"),
        (libc::SIGILL, "SIGILL"),
        (libc::SIGFPE, "SIGFPE"),
    ] {
        let a = query_sigaction(sig);
        let h = a.sa_sigaction;
        let what = if h == libc::SIG_DFL || h == libc::SIG_IGN {
            Some("no handler".to_string())
        } else if a.sa_flags & libc::SA_SIGINFO == 0 {
            Some(format!("flags {:#x} without SA_SIGINFO", a.sa_flags))
        } else if sig == libc::SIGSEGV && a.sa_flags & libc::SA_ONSTACK == 0 {
            Some(format!("flags {:#x} without SA_ONSTACK", a.sa_flags))
        } else {
            let file = handler_file(h);
            (!file.ends_with("libcoreclr.so")).then(|| format!("handler in {file:?}"))
        };
        if let Some(w) = what {
            return Err(format!(
                "in process: {name}'s handler is not CoreCLR's with SA_SIGINFO ({w}): a managed \
                 fault would kill bb; ngspice must be initialised before librenode"
            ));
        }
    }
    Ok(())
}

fn query_sigaction(sig: c_int) -> libc::sigaction {
    // SAFETY: a query only (no new action); `old` is a plain C struct.
    unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        libc::sigaction(sig, std::ptr::null(), &mut old);
        old
    }
}

/// The shared object a signal handler's address lies in.
fn handler_file(h: libc::sighandler_t) -> String {
    // SAFETY: dladdr only reads the loader's tables; a zeroed Dl_info is
    // its documented out-parameter.
    unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        if libc::dladdr(h as *const c_void, &mut info) != 0 && !info.dli_fname.is_null() {
            CStr::from_ptr(info.dli_fname)
                .to_string_lossy()
                .into_owned()
        } else {
            format!("{h:#x}")
        }
    }
}

fn gettid() -> i64 {
    // SAFETY: gettid(2) has no arguments and cannot fail.
    unsafe { libc::syscall(libc::SYS_gettid) }
}

/// Park this thread for the rest of the process.
fn park_forever() -> ! {
    loop {
        std::thread::park();
    }
}

// --- librenode's C ABI (1.17.1 `librenode.h`, `dnne.h`).

type ReqHandler = unsafe extern "C" fn(*mut c_void, *const u8, u32, *mut c_void);
type RespHandler = unsafe extern "C" fn(*mut c_void, *const u8, u32);
type FailureFn = unsafe extern "C" fn(c_int, c_int);

/// librenode's exports this engine uses, resolved once and kept (with the
/// libraries) for the process's life.
struct Lib {
    _stdcxx: libloading::os::unix::Library,
    _renode: libloading::os::unix::Library,
    set_failure_callback: unsafe extern "C" fn(FailureFn),
    try_preload: unsafe extern "C" fn() -> c_int,
    init: unsafe extern "C" fn(*const c_char, i32, i32) -> c_int,
    exec_ex: unsafe extern "C" fn(*const c_char, *mut c_char, i32, *mut c_char, i32) -> c_int,
    open:
        unsafe extern "C" fn(*const c_char, ReqHandler, *mut c_void, u8, *mut *mut c_void) -> c_int,
    request: unsafe extern "C" fn(*mut c_void, *const u8, u32, RespHandler, *mut c_void) -> c_int,
    respond: unsafe extern "C" fn(*mut c_void, *const u8, u32) -> c_int,
    close: unsafe extern "C" fn(*mut c_void) -> c_int,
}

fn load(path: &Path) -> Result<Lib, String> {
    use libloading::os::unix::{Library, RTLD_GLOBAL, RTLD_LOCAL, RTLD_NOW};
    // SAFETY: loading libstdc++ runs its static constructors only.
    let stdcxx = unsafe { Library::open(Some("libstdc++.so.6"), RTLD_NOW | RTLD_GLOBAL) }
        .map_err(|e| format!("libstdc++.so.6 (librenode imports it): {e}"))?;
    // SAFETY: librenode's constructors set up DNNE's state; no managed
    // code runs before try_preload_runtime.
    let r = unsafe { Library::open(Some(path), RTLD_NOW | RTLD_LOCAL) }
        .map_err(|e| format!("{}: {e}", path.display()))?;
    macro_rules! sym {
        ($n:literal) => {
            // SAFETY: the prototypes are librenode.h's and dnne.h's.
            *unsafe { r.get($n) }.map_err(|e| {
                format!(
                    "{} has no {} (Renode 1.17.1's librenode exports it): {e}",
                    path.display(),
                    String::from_utf8_lossy(&$n[..$n.len() - 1])
                )
            })?
        };
    }
    Ok(Lib {
        set_failure_callback: sym!(b"set_failure_callback\0"),
        try_preload: sym!(b"try_preload_runtime\0"),
        init: sym!(b"renode_init\0"),
        exec_ex: sym!(b"renode_exec_command_ex\0"),
        open: sym!(b"renode_external_control_open\0"),
        request: sym!(b"renode_external_control_request\0"),
        respond: sym!(b"renode_external_control_respond\0"),
        close: sym!(b"renode_external_control_close\0"),
        _stdcxx: stdcxx,
        _renode: r,
    })
}

static LIB: OnceLock<Lib> = OnceLock::new();

unsafe extern "C" fn on_dnne_failure(kind: c_int, rc: c_int) {
    let _ = catch_unwind(|| {
        eprintln!("bb: DNNE could not load .NET (type {kind}, rc {rc}); the process aborts");
    });
}

/// Copies a response into the `Vec<u8>` behind `ctx`.
unsafe extern "C" fn on_response(ctx: *mut c_void, msg: *const u8, size: u32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if ctx.is_null() {
            return;
        }
        // SAFETY: ctx is the `&mut Vec<u8>` Native::request passed, alive
        // for the call; msg is valid for `size` bytes during it.
        let v = unsafe { &mut *ctx.cast::<Vec<u8>>() };
        v.clear();
        if !msg.is_null() && size > 0 {
            v.extend_from_slice(unsafe { std::slice::from_raw_parts(msg, size as usize) });
        }
    }));
}

/// librenode's request handler: `ctx` is the process's [`HostShared`].
unsafe extern "C" fn on_request(ctx: *mut c_void, msg: *const u8, size: u32, token: *mut c_void) {
    if ctx.is_null() {
        // Nothing to report to: leave the request unanswered on this
        // thread for ever (Renode would otherwise run on).
        park_forever();
    }
    // SAFETY: ctx is the leaked HostShared that open was given.
    let shared: &'static HostShared = unsafe { &*ctx.cast::<HostShared>() };
    let payload = if msg.is_null() || size == 0 {
        Vec::new()
    } else {
        // SAFETY: msg is valid for `size` bytes during this call.
        unsafe { std::slice::from_raw_parts(msg, size as usize) }.to_vec()
    };
    let r = catch_unwind(AssertUnwindSafe(|| {
        shared.renode_request(payload, token as usize)
    }));
    if r.is_err() {
        shared.break_and_park("a panic in the in-process request handler".into());
    }
}

/// What the router needs from librenode (a fake in the unit tests).
pub(crate) trait Native: Send + Sync {
    /// `renode_external_control_request` on the calling thread: the
    /// response, or librenode's non-zero status.
    fn request(&self, payload: &[u8]) -> Result<Vec<u8>, i32>;
    /// `renode_external_control_respond` to the request `token` names.
    fn respond(&self, token: usize, payload: &[u8]) -> i32;
    /// `renode_external_control_close`, then the monitor's `quit`: their
    /// statuses.
    fn close_and_quit(&self) -> (i32, i32);
}

/// The open endpoint (one runtime, so one endpoint, per process).
static ENDPOINT: AtomicUsize = AtomicUsize::new(0);

/// The real [`Native`]: librenode's exports and the open [`ENDPOINT`].
struct RealNative {
    lib: &'static Lib,
}

impl Native for RealNative {
    fn request(&self, payload: &[u8]) -> Result<Vec<u8>, i32> {
        let mut buf: Vec<u8> = Vec::new();
        // SAFETY: the endpoint is open (requests are sent only after the
        // open); payload and buf outlive the call, which returns only with
        // the response handed to on_response.
        let rc = unsafe {
            (self.lib.request)(
                ENDPOINT.load(Ordering::SeqCst) as *mut c_void,
                payload.as_ptr(),
                payload.len() as u32,
                on_response,
                (&mut buf as *mut Vec<u8>).cast(),
            )
        };
        if rc == 0 {
            Ok(buf)
        } else {
            Err(rc)
        }
    }

    fn respond(&self, token: usize, payload: &[u8]) -> i32 {
        // SAFETY: token is the transaction token of a request whose handler
        // is still running on this thread.
        unsafe { (self.lib.respond)(token as *mut c_void, payload.as_ptr(), payload.len() as u32) }
    }

    fn close_and_quit(&self) -> (i32, i32) {
        let ep = ENDPOINT.swap(0, Ordering::SeqCst);
        let close = if ep == 0 {
            0
        } else {
            // SAFETY: no request is in progress (the caller is T0 at its
            // top level).
            unsafe { (self.lib.close)(ep as *mut c_void) }
        };
        let (quit, _, _) = exec(self.lib, "quit");
        (close, quit)
    }
}

/// `renode_exec_command_ex`: status, output, error text.
fn exec(lib: &Lib, cmd: &str) -> (i32, String, String) {
    let Ok(c) = CString::new(cmd) else {
        return (1, String::new(), format!("a NUL in {cmd:?}"));
    };
    let mut out = vec![0 as c_char; EXEC_BUF];
    let mut err = vec![0 as c_char; EXEC_BUF];
    // SAFETY: both buffers are EXEC_BUF bytes; Renode writes at most that,
    // NUL-terminated.
    let rc = unsafe {
        (lib.exec_ex)(
            c.as_ptr(),
            out.as_mut_ptr(),
            EXEC_BUF as i32,
            err.as_mut_ptr(),
            EXEC_BUF as i32,
        )
    };
    let text = |b: &[c_char]| {
        // SAFETY: zero-initialised and NUL-terminated by Renode.
        unsafe { CStr::from_ptr(b.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    };
    (rc, text(&out), text(&err))
}

// --- The router.

const TYPE_REQUEST: u8 = 0;
const TYPE_EVENT_REQUEST: u8 = 1;

/// Engine to Renode.
enum ToHost {
    /// A client request, or an answer to a Renode request.
    Frame { id: u16, payload: Vec<u8> },
    /// Close the endpoint and quit (T0 at its top level only).
    Shutdown(Sender<(i32, i32)>),
}

/// Renode to engine.
enum FromHost {
    Frame {
        id: u16,
        payload: Vec<u8>,
    },
    /// The transport broke (a protocol violation, a librenode failure).
    Broken(String),
}

/// An open Renode request.
struct OpenReq {
    id: u16,
    tid: i64,
    /// Its answer's inbox: `None` for T0's own.
    inbox: Option<Sender<ToHost>>,
}

#[derive(Default)]
struct RouterState {
    /// T0's thread id, once it serves.
    t0: Option<i64>,
    /// Open Renode requests, outermost first.
    open: Vec<OpenReq>,
    /// T0 is executing a top-level client request.
    busy: bool,
    broken: Option<String>,
}

/// T0's phase.
const PHASE_STARTING: u8 = 0;
const PHASE_SERVING: u8 = 1;
const PHASE_DONE: u8 = 2;

/// The router's state, shared by the engine, T0 and every Renode thread
/// that raises a request; leaked for the process's life (it is the
/// endpoint's context, which Renode may use until the process ends).
pub(crate) struct HostShared {
    native: OnceLock<Box<dyn Native>>,
    t0_tx: Sender<ToHost>,
    t0_rx: Mutex<Receiver<ToHost>>,
    to_engine: Sender<FromHost>,
    state: Mutex<RouterState>,
    next_id: AtomicU16,
    phase: AtomicU8,
    /// Messages sent towards the engine (frames and breakages), delivered
    /// or not; read by [`frames_to_engine`].
    sent: AtomicU64,
}

impl HostShared {
    /// A new router (leaked) and the engine's receiving end.
    fn new() -> (&'static HostShared, Receiver<FromHost>) {
        let (t0_tx, t0_rx) = channel();
        let (to_engine, from) = channel();
        let s = Box::leak(Box::new(HostShared {
            native: OnceLock::new(),
            t0_tx,
            t0_rx: Mutex::new(t0_rx),
            to_engine,
            state: Mutex::new(RouterState::default()),
            next_id: AtomicU16::new(0),
            phase: AtomicU8::new(PHASE_STARTING),
            sent: AtomicU64::new(0),
        }));
        (s, from)
    }

    fn state(&self) -> MutexGuard<'_, RouterState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every message towards the engine goes through here (counted).
    fn send_to_engine(&self, m: FromHost) -> Result<(), std::sync::mpsc::SendError<FromHost>> {
        self.sent.fetch_add(1, Ordering::SeqCst);
        self.to_engine.send(m)
    }

    fn native(&self) -> &dyn Native {
        self.native
            .get()
            .expect("librenode bound before any request")
            .as_ref()
    }

    /// The calling thread is T0.
    fn become_t0(&self) {
        self.state().t0 = Some(gettid());
    }

    /// Renode idle: T0 serving at its top level, no client request in
    /// progress, no Renode request open, not broken.
    fn idle(&self) -> bool {
        let st = self.state();
        self.phase.load(Ordering::SeqCst) == PHASE_SERVING
            && !st.busy
            && st.open.is_empty()
            && st.broken.is_none()
    }

    fn broken(&self) -> Option<String> {
        self.state().broken.clone()
    }

    /// Report a broken transport to the engine and park this thread.
    fn break_and_park(&self, msg: String) -> ! {
        {
            let mut st = self.state();
            if st.broken.is_none() {
                st.broken = Some(msg.clone());
            }
        }
        let _ = self.send_to_engine(FromHost::Broken(msg));
        park_forever()
    }

    fn t0_recv(&self) -> Option<ToHost> {
        let rx = self.t0_rx.lock().unwrap_or_else(|e| e.into_inner());
        rx.recv().ok()
    }

    /// T0's top level: serve client requests until a shutdown.
    fn serve(&self) {
        self.phase.store(PHASE_SERVING, Ordering::SeqCst);
        loop {
            match self.t0_recv() {
                Some(ToHost::Frame { id, payload }) => {
                    if payload.get(2).copied() == Some(TYPE_REQUEST) {
                        self.serve_request(id, &payload, true);
                    } else {
                        // Routing never puts anything else here.
                        self.break_and_park(format!(
                            "in-process External Control: a frame of type {:?} (id {id:#06x}) \
                             reached Renode's host thread with no Renode request open",
                            payload.get(2)
                        ));
                    }
                }
                Some(ToHost::Shutdown(reply)) => {
                    let r = self.native().close_and_quit();
                    self.phase.store(PHASE_DONE, Ordering::SeqCst);
                    let _ = reply.send(r);
                    return;
                }
                // Every sender is in this leaked struct: never.
                None => park_forever(),
            }
        }
    }

    /// Execute a client request on this thread and send its response.
    fn serve_request(&self, id: u16, payload: &[u8], top: bool) {
        if top {
            self.state().busy = true;
        }
        let r = self.native().request(payload);
        if top {
            // Before the response: once the engine has it, Renode is idle.
            self.state().busy = false;
        }
        match r {
            Ok(resp) => {
                let _ = self.send_to_engine(FromHost::Frame { id, payload: resp });
            }
            Err(rc) => self.break_and_park(format!(
                "renode_external_control_request returned {rc} (Renode printed the exception on \
                 bb's stderr)"
            )),
        }
    }

    /// A request Renode raised on the calling thread: hand it to the engine
    /// and wait for its answer, serving nested client requests on T0.
    fn renode_request(&self, payload: Vec<u8>, token: usize) {
        let me = gettid();
        let id = 0x8000 | (self.next_id.fetch_add(1, Ordering::SeqCst) & 0x7FFF);
        let rx = {
            let mut st = self.state();
            if let Some(b) = &st.broken {
                let b = b.clone();
                drop(st);
                self.break_and_park(b);
            }
            if let Some(top) = st.open.last() {
                if top.tid != me {
                    let msg = format!(
                        "in-process External Control: Renode request {id:#06x} on thread {me} while \
                         request {:#06x} is open on thread {} (two Renode requests at once)",
                        top.id, top.tid
                    );
                    drop(st);
                    self.break_and_park(msg);
                }
            }
            let (inbox, rx) = if st.t0 == Some(me) {
                (None, None)
            } else {
                let (tx, rx) = channel();
                (Some(tx), Some(rx))
            };
            st.open.push(OpenReq { id, tid: me, inbox });
            // Deliver before any other thread can see this request open (an
            // mpsc send never blocks): otherwise another thread's "two
            // Renode requests at once" could reach the engine first.
            if self
                .send_to_engine(FromHost::Frame { id, payload })
                .is_err()
            {
                drop(st);
                park_forever();
            }
            rx
        };
        loop {
            let m = match &rx {
                Some(rx) => rx.recv().ok(),
                None => self.t0_recv(),
            };
            match m {
                Some(ToHost::Frame { payload: p, .. })
                    if !matches!(p.get(2), Some(&TYPE_REQUEST) | Some(&TYPE_EVENT_REQUEST)) =>
                {
                    // Routed here as this request's answer (Wire::send
                    // checked its id and closed the request).
                    let rc = self.native().respond(token, &p);
                    if rc != 0 {
                        self.break_and_park(format!(
                            "renode_external_control_respond returned {rc}"
                        ));
                    }
                    return;
                }
                Some(ToHost::Frame {
                    id: cid,
                    payload: p,
                }) => {
                    // A client request nested in this one (only T0's inbox
                    // gets one).
                    self.serve_request(cid, &p, false)
                }
                Some(ToHost::Shutdown(_)) => self.break_and_park(
                    "in-process External Control: a shutdown while a Renode request is open".into(),
                ),
                None => park_forever(),
            }
        }
    }

    /// Route one frame from the engine (see the module docs).
    fn route(&self, id: u16, payload: &[u8]) -> io::Result<()> {
        let mut st = self.state();
        if let Some(b) = &st.broken {
            return Err(io::Error::other(b.clone()));
        }
        let fail = |st: &mut RouterState, msg: String| {
            st.broken = Some(msg.clone());
            Err(io::Error::other(msg))
        };
        let Some(&rtype) = payload.get(2) else {
            return fail(
                &mut st,
                format!(
                    "in-process External Control: a short frame ({} bytes)",
                    payload.len()
                ),
            );
        };
        let frame = ToHost::Frame {
            id,
            payload: payload.to_vec(),
        };
        match rtype {
            TYPE_REQUEST => {
                if let Some(top) = st.open.last() {
                    if top.inbox.is_some() {
                        let (oid, otid) = (top.id, top.tid);
                        return fail(
                            &mut st,
                            format!(
                                "in-process External Control: a client request (id {id:#06x}) \
                                 while Renode's request {oid:#06x} is open on thread {otid}, \
                                 which only answers serve (over TCP it would deadlock)"
                            ),
                        );
                    }
                } else if st.busy {
                    return fail(
                        &mut st,
                        format!(
                            "in-process External Control: a client request (id {id:#06x}) while \
                             another is in progress and no Renode request is open"
                        ),
                    );
                }
                self.t0_tx.send(frame).map_err(|_| {
                    io::Error::new(io::ErrorKind::BrokenPipe, "Renode's host thread is gone")
                })
            }
            TYPE_EVENT_REQUEST => fail(
                &mut st,
                format!(
                    "in-process External Control: an event request from the client (id {id:#06x})"
                ),
            ),
            _ => {
                let Some(top) = st.open.last() else {
                    return fail(
                        &mut st,
                        format!(
                            "in-process External Control: an answer id {id:#06x} with no open \
                             Renode request"
                        ),
                    );
                };
                if top.id != id {
                    let oid = top.id;
                    return fail(
                        &mut st,
                        format!(
                            "in-process External Control: answer id {id:#06x} for Renode's open \
                             request {oid:#06x}"
                        ),
                    );
                }
                let top = st.open.pop().expect("an open request");
                drop(st);
                let sent = match top.inbox {
                    None => self.t0_tx.send(frame),
                    Some(tx) => tx.send(frame),
                };
                sent.map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "Renode's requesting thread is gone",
                    )
                })
            }
        }
    }
}

/// The engine's end of the in-process transport: what
/// [`crate::protocol::Client`] reads and writes envelopes through.
pub struct Wire {
    shared: &'static HostShared,
    from: Receiver<FromHost>,
    timeout: Option<Duration>,
    closed: bool,
}

impl Wire {
    /// Send one frame (the envelope's id and payload).
    pub fn send(&mut self, id: u16, payload: &[u8]) -> io::Result<()> {
        if self.closed {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "in-process External Control: closed",
            ));
        }
        self.shared.route(id, payload)
    }

    /// The next frame from Renode, within the read timeout.
    pub fn recv(&mut self) -> io::Result<(u16, Vec<u8>)> {
        let m = match self.timeout {
            Some(t) => self.from.recv_timeout(t).map_err(|e| match e {
                RecvTimeoutError::Timeout => io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("in-process External Control: nothing from Renode within {t:?}"),
                ),
                RecvTimeoutError::Disconnected => io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "in-process External Control: Renode's side is gone",
                ),
            })?,
            None => self.from.recv().map_err(|_| {
                io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "in-process External Control: Renode's side is gone",
                )
            })?,
        };
        match m {
            FromHost::Frame { id, payload } => Ok((id, payload)),
            FromHost::Broken(s) => Err(io::Error::other(s)),
        }
    }

    /// Replace the read timeout (`None`: wait for ever).
    pub fn set_read_timeout(&mut self, t: Option<Duration>) {
        self.timeout = t;
    }

    /// Later sends fail. Renode is not told: the engine's teardown decides
    /// (see the module docs).
    pub fn close(&mut self) {
        self.closed = true;
    }
}

// --- The engine's handle on T0.

/// What T0 needs to start Renode.
pub(crate) struct Session {
    pub name: String,
    pub lib: PathBuf,
    pub workdir: PathBuf,
    pub script: PathBuf,
    pub log: PathBuf,
    pub cwd: PathBuf,
}

/// The engine's in-process Renode: T0 and the router.
pub(crate) struct Host {
    shared: &'static HostShared,
    t0: Option<std::thread::JoinHandle<()>>,
    ready: Option<Receiver<Result<(), String>>>,
    from: Option<Receiver<FromHost>>,
    /// The runtime was given up ([`Host::abandon`]).
    abandoned: bool,
}

impl Host {
    /// The checks that need nothing loaded and the runtime state, then T0.
    /// Returns at once; [`Host::wait_ready`] waits for the session.
    pub(crate) fn spawn(s: Session) -> Result<Host, String> {
        {
            let mut rt = runtime();
            if !matches!(*rt, RuntimeState::Unloaded) {
                return Err(rt.refusal(&s.name));
            }
            *rt = RuntimeState::Live;
        }
        prepare_env();
        let (shared, from) = HostShared::new();
        // One runtime per process, so one router (checked above).
        let _ = ROUTER.set(shared);
        let (ready_tx, ready) = channel();
        let t0 = std::thread::Builder::new()
            .name("bb-renode-host".into())
            .stack_size(T0_STACK)
            .spawn(move || t0_main(shared, s, ready_tx))
            .map_err(|e| {
                set_runtime(RuntimeState::Failed(format!("spawn: {e}")));
                format!("in process: spawn Renode's host thread: {e}")
            })?;
        Ok(Host {
            shared,
            t0: Some(t0),
            ready: Some(ready),
            from: Some(from),
            abandoned: false,
        })
    }

    /// Wait until T0 has run the session and opened the endpoint.
    pub(crate) fn wait_ready(&mut self, deadline: Instant) -> Result<Wire, String> {
        let ready = self.ready.take().expect("wait_ready once");
        let left = deadline.saturating_duration_since(Instant::now());
        match ready.recv_timeout(left) {
            Ok(Ok(())) => Ok(Wire {
                shared: self.shared,
                from: self.from.take().expect("the engine's receiver"),
                timeout: None,
                closed: false,
            }),
            Ok(Err(e)) => Err(e),
            Err(RecvTimeoutError::Timeout) => Err(format!(
                "in process: Renode did not start within the startup timeout ({left:?} left at \
                 the wait)"
            )),
            Err(RecvTimeoutError::Disconnected) => {
                Err("in process: Renode's host thread ended during startup".into())
            }
        }
    }

    /// T0 serving at its top level with nothing in flight.
    pub(crate) fn idle(&self) -> bool {
        !self.abandoned && self.shared.idle()
    }

    /// T0 has returned (a load or init failure, or a shutdown).
    fn t0_done(&self) -> bool {
        self.t0.as_ref().is_none_or(|h| h.is_finished())
    }

    /// The transport's breakage, if any.
    pub(crate) fn broken(&self) -> Option<String> {
        self.shared.broken()
    }

    /// Close the endpoint, quit Renode, join T0, and remove Renode's own
    /// temporary directory. Only when [`Host::idle`]; otherwise
    /// [`Host::abandon`].
    pub(crate) fn shutdown(&mut self) -> Result<(i32, i32), String> {
        if !self.idle() {
            return Err("in process: Renode is not idle".into());
        }
        let (tx, rx) = channel();
        self.shared
            .t0_tx
            .send(ToHost::Shutdown(tx))
            .map_err(|_| "in process: Renode's host thread is gone".to_string())?;
        match rx.recv_timeout(SHUTDOWN_WAIT) {
            Ok(r) => {
                if let Some(h) = self.t0.take() {
                    let _ = h.join();
                }
                set_runtime(RuntimeState::Quit);
                // Renode's TemporaryFilesManager directory (Path.GetTempPath
                // + "renode-" + pid): this process's, and the runtime has
                // quit.
                let _ = std::fs::remove_dir_all(
                    std::env::temp_dir().join(format!("renode-{}", std::process::id())),
                );
                Ok(r)
            }
            Err(_) => {
                self.abandon("the shutdown did not finish within 10 s");
                Err("in process: Renode did not quit within 10 s".into())
            }
        }
    }

    /// Leave Renode where it is: T0 stays parked, Renode never runs on.
    pub(crate) fn abandon(&mut self, why: &str) {
        self.abandoned = true;
        set_runtime(RuntimeState::Abandoned(why.to_string()));
        // Detach T0.
        drop(self.t0.take());
    }

    /// A start failed: quit Renode when it is idle, else leave it stopped.
    /// Returns whether the workdir must be kept (T0 may still read it).
    pub(crate) fn abort(mut self) -> bool {
        // PHASE_DONE: T0 is returning (it is set only on T0's failure
        // branches and after a shutdown, each followed by T0's return), so
        // the join is bounded; `is_finished` alone can still be false here.
        if self.t0_done() || self.shared.phase.load(Ordering::SeqCst) == PHASE_DONE {
            if let Some(h) = self.t0.take() {
                let _ = h.join();
            }
            return false;
        }
        if self.idle() && self.shutdown().is_ok() {
            return false;
        }
        if !self.abandoned {
            self.abandon("the engine's start failed with Renode busy");
        }
        true
    }
}

/// T0: load, start the runtime, run the session, open the endpoint, then
/// serve.
fn t0_main(shared: &'static HostShared, s: Session, ready: Sender<Result<(), String>>) {
    shared.become_t0();
    // bb's actions, before anything of .NET is loaded: CoreCLR's runtime
    // start (try_preload_runtime) installs its own for SIGINT, SIGQUIT and
    // SIGTERM already.
    let signals = save_signals();
    let lib = match LIB.get() {
        Some(l) => Ok(l),
        None => load(&s.lib).map(|l| LIB.get_or_init(|| l)),
    };
    let lib = match lib {
        Ok(l) => l,
        Err(e) => {
            set_runtime(RuntimeState::Failed(e.clone()));
            shared.phase.store(PHASE_DONE, Ordering::SeqCst);
            let _ = ready.send(Err(format!("{}: in process: {e}", s.name)));
            return;
        }
    };
    // SAFETY: DNNE's documented entry points; the callback is a 'static fn.
    let rc = unsafe {
        (lib.set_failure_callback)(on_dnne_failure);
        (lib.try_preload)()
    };
    if rc != 0 {
        let e = format!(
            "DNNE could not start the .NET runtime of {} (rc {rc})",
            s.lib.display()
        );
        set_runtime(RuntimeState::Failed(e.clone()));
        shared.phase.store(PHASE_DONE, Ordering::SeqCst);
        let _ = ready.send(Err(format!("{}: in process: {e}", s.name)));
        return;
    }
    let _ = shared.native.set(Box::new(RealNative { lib }));
    if let Err(e) = start_runtime(lib, &s, &signals) {
        set_runtime(RuntimeState::Abandoned(e.clone()));
        shared.phase.store(PHASE_DONE, Ordering::SeqCst);
        let _ = ready.send(Err(format!("{}: in process: {e}", s.name)));
        return;
    }
    // From here on T0 serves (a failed session still quits cleanly).
    let session = run_session(lib, shared, &s);
    restore_signals(&signals);
    // Serving before the engine hears the result: a failed start then
    // finds Renode idle and quits it.
    shared.phase.store(PHASE_SERVING, Ordering::SeqCst);
    match session {
        Ok(()) => {
            let _ = ready.send(Ok(()));
        }
        Err(e) => {
            let _ = ready.send(Err(e));
        }
    }
    shared.serve();
}

/// The signals whose actions stay bb's in process.
const BB_SIGNALS: [c_int; 5] = [
    libc::SIGINT,
    libc::SIGTERM,
    libc::SIGHUP,
    libc::SIGQUIT,
    libc::SIGPIPE,
];

/// bb's actions of [`BB_SIGNALS`], read before `renode_init`.
fn save_signals() -> Vec<(c_int, libc::sigaction)> {
    BB_SIGNALS
        .iter()
        .map(|&g| (g, query_sigaction(g)))
        .collect()
}

/// Put bb's actions back. CoreCLR installs its own for SIGINT, SIGQUIT and
/// SIGTERM when the runtime starts, and System.Native its own for SIGINT
/// and SIGQUIT in `renode_init` (seen by `tests/inproc.rs`'s
/// `process_effects`); this runs after `renode_init` and again after the
/// session.
fn restore_signals(saved: &[(c_int, libc::sigaction)]) {
    for (g, a) in saved {
        // SAFETY: re-installs an action read with sigaction(2).
        unsafe { libc::sigaction(*g, a, std::ptr::null_mut()) };
    }
}

/// `renode_init` with fd 1 pointed at `renode.log`, the working directory
/// at the workdir, and bb's signal actions put back after it.
fn start_runtime(lib: &Lib, s: &Session, saved: &[(c_int, libc::sigaction)]) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&s.log)
        .map_err(|e| format!("{}: {e}", s.log.display()))?;
    let stdout = io::stdout();
    let mut lock = stdout.lock();
    let _ = lock.flush();
    // SAFETY: plain fd calls on fd 1 and our own file; Rust's stdout lock
    // keeps bb's threads from writing meanwhile.
    let saved_fd = unsafe { libc::dup(1) };
    if saved_fd < 0 {
        return Err(format!("dup(1): {}", io::Error::last_os_error()));
    }
    unsafe { libc::dup2(log.as_raw_fd(), 1) };
    let cd = std::env::set_current_dir(&s.workdir);
    // SAFETY: renode_init(NULL, -1, -1): no script, no telnet, no robot.
    let rc = if cd.is_ok() {
        unsafe { (lib.init)(std::ptr::null(), -1, -1) }
    } else {
        -2
    };
    let back = std::env::set_current_dir(&s.cwd);
    unsafe {
        libc::dup2(saved_fd, 1);
        libc::close(saved_fd);
    }
    drop(lock);
    restore_signals(saved);
    if let Err(e) = cd {
        return Err(format!("chdir {}: {e}", s.workdir.display()));
    }
    if let Err(e) = back {
        return Err(format!("chdir back to {}: {e}", s.cwd.display()));
    }
    if rc != 0 {
        return Err(format!(
            "renode_init returned {rc} (Renode printed the exception on bb's stderr)"
        ));
    }
    Ok(())
}

/// The session's `include`, its monitor output appended to `renode.log`,
/// the working-directory check, and the endpoint's open.
fn run_session(lib: &Lib, shared: &'static HostShared, s: &Session) -> Result<(), String> {
    let script = s
        .script
        .to_str()
        .ok_or_else(|| format!("{} is not UTF-8", s.script.display()))?;
    // The session's own monitor text. An included script's lines write to
    // the monitor's default interaction, not to the include's writer
    // (Monitor.TryExecuteScript parses each line with no writer; read in
    // 1.17.1's source), and librenode leaves that interaction on a shell
    // over a DummyIOSource (CommandLineInterface.PrepareShell, read): so a
    // session that failed said nothing about why (gate 5, A3). The default
    // interaction is an eater for the include's duration, and its text goes
    // to renode.log, where the TCP console's text goes, and into the error.
    // The include itself is unchanged.
    let capture = exec(lib, SESSION_CAPTURE_ON);
    let (rc, out, err) = exec(lib, &format!("include @{script}"));
    // The read-back's status is not checked: it is non-zero whenever the
    // session wrote an error (its stderr is that error), and a failure of the
    // read-back itself shows in its own error text.
    let (cap_out, cap_err) = if capture.0 == 0 {
        let c = exec(lib, SESSION_CAPTURE_OFF);
        (c.1, c.2)
    } else {
        (
            String::new(),
            format!(
                "(bb: the session's monitor text was not captured: {})\n",
                capture.2.trim()
            ),
        )
    };
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&s.log) {
        for t in [&out, &err, &cap_out, &cap_err] {
            let _ = f.write_all(t.as_bytes());
        }
    }
    if rc != 0 {
        let why: Vec<&str> = [&err, &cap_err, &cap_out]
            .iter()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .collect();
        return Err(format!(
            "in process: the session failed (status {rc}): {}",
            why.join("\n")
        ));
    }
    if std::env::current_dir().ok().as_deref() != Some(s.cwd.as_path()) {
        let _ = std::env::set_current_dir(&s.cwd);
        eprintln!(
            "{}: in process: the session changed the working directory; restored {}",
            s.name,
            s.cwd.display()
        );
    }
    let name = CString::new("bb").expect("no NUL");
    let mut ep: *mut c_void = std::ptr::null_mut();
    // SAFETY: the context is the leaked HostShared (alive for the process),
    // the handler a 'static fn; serializeRequests 0 (bb never sends from
    // two threads, and serialisation would refuse a nested request).
    let rc = unsafe {
        (lib.open)(
            name.as_ptr(),
            on_request,
            (shared as *const HostShared).cast_mut().cast(),
            0,
            &mut ep,
        )
    };
    if rc != 0 || ep.is_null() {
        return Err(format!(
            "in process: renode_external_control_open returned {rc}"
        ));
    }
    ENDPOINT.store(ep as usize, Ordering::SeqCst);
    Ok(())
}

#[cfg(test)]
mod tests;
