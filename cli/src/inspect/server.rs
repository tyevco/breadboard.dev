//! The inspector's HTTP server (ADR-017 D10): a small HTTP/1.1 subset on
//! `std::net::TcpListener`, bound to `127.0.0.1`, read-only.
//!
//! - one accept thread (`bb-inspect-listen`) and at most
//!   [`MAX_HANDLERS`] handler threads (`bb-inspect-http`); one more
//!   connection gets 503 and is closed;
//! - a 2 s read timeout, a 5 s write timeout, a request head of at most
//!   16 KiB (431 beyond it), no request body (400);
//! - `GET` or `HEAD` only (405), a `Host` of `127.0.0.1`, `localhost` or
//!   `[::1]` with any port (421 otherwise, against DNS rebinding);
//! - every path under `/<token>/`, matched exactly; anything else, and a
//!   `%` or `..` anywhere, is the same 404;
//! - `Connection: close` on every reply, no keep-alive, no chunking.
//!
//! The handlers clone the three cells under their locks, build the reply
//! outside them, and never call an engine, write a file or touch any socket
//! but their own connection.

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bb_cpu_renode::gdb::{GdbStatus, SharedStopView};
use bb_cpu_renode::CpuInspect;

use super::map::InspectMap;
use super::probe::KernelView;
use super::snapshot;

/// The page (D12), served from memory.
pub const INDEX_HTML: &str = include_str!("page/index.html");
pub const APP_JS: &str = include_str!("page/app.js");
pub const APP_CSS: &str = include_str!("page/app.css");

/// At most this many handler threads at a time (D10).
pub const MAX_HANDLERS: usize = 8;
/// The largest request head (D10).
pub const MAX_HEAD: usize = 16 * 1024;
/// The longest long-poll (D10).
pub const MAX_WAIT_MS: u64 = 10_000;
const READ_TIMEOUT: Duration = Duration::from_secs(2);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// How often a long-poll reads the cells again (D10).
const POLL: Duration = Duration::from_millis(20);
/// How long shutdown gives the handlers (D10).
const GRACE: Duration = Duration::from_secs(1);

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; \
                   connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Page,
    Script,
    Style,
    Board,
    /// "main/4" for `sheet/main/4.svg`: a board and a page's key (its
    /// position in page order, ADR-017 Amendment 1).
    Sheet(String),
    /// ("main", "top") for `pcb/main/top.svg`: a board and a side of its
    /// layout, `top` or `bottom` (ADR-017 Amendment 3).
    Pcb(String, String),
    Snapshot {
        since: Option<String>,
        wait_ms: u64,
    },
}

/// 400, 404, 405, 421, 431 and 503 (D10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    BadRequest,
    NotFound,
    MethodNotAllowed,
    WrongHost,
    TooLarge,
    Busy,
}

impl Reject {
    fn status(self) -> (u16, &'static str) {
        match self {
            Reject::BadRequest => (400, "Bad Request"),
            Reject::NotFound => (404, "Not Found"),
            Reject::MethodNotAllowed => (405, "Method Not Allowed"),
            Reject::WrongHost => (421, "Misdirected Request"),
            Reject::TooLarge => (431, "Request Header Fields Too Large"),
            Reject::Busy => (503, "Service Unavailable"),
        }
    }
}

/// A port: one to five decimal digits.
fn port_ok(p: &str) -> bool {
    !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit())
}

/// The `Host` check of D10: the host name only, `127.0.0.1`, `localhost`
/// or `[::1]`, with any port or none.
fn host_ok(v: &str) -> bool {
    if let Some(rest) = v.strip_prefix('[') {
        let Some((inside, after)) = rest.split_once(']') else {
            return false;
        };
        let port = after.is_empty() || after.strip_prefix(':').is_some_and(port_ok);
        return port && inside == "::1";
    }
    let name = match v.rsplit_once(':') {
        Some((n, p)) if port_ok(p) => n,
        Some(_) => return false,
        None => v,
    };
    name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost")
}

/// A plain route name: letters, digits, `_`, `-` and `.`, not empty.
fn plain(x: &str) -> bool {
    !x.is_empty()
        && x.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

/// A sheet route's key: `<board>/<page>`, each a plain name.
fn sheet_key(s: &str) -> Option<String> {
    let (b, p) = s.split_once('/')?;
    (plain(b) && plain(p)).then(|| s.to_string())
}

/// A layout route's key: `<board>/<side>`, the board a plain name, the
/// side `top` or `bottom` (ADR-017 Amendment 3).
fn pcb_key(s: &str) -> Option<(String, String)> {
    let (b, side) = s.split_once('/')?;
    (plain(b) && matches!(side, "top" | "bottom")).then(|| (b.to_string(), side.to_string()))
}

/// Parse one request head against the token; pure. The `Host` check is
/// on the host name only (D10). The `bool` is true for `HEAD`. (`Busy` is
/// decided by the accept thread, not here.)
pub fn route(head: &[u8], token: &str) -> Result<(Route, bool), Reject> {
    if head.len() > MAX_HEAD {
        return Err(Reject::TooLarge);
    }
    let text = std::str::from_utf8(head).map_err(|_| Reject::BadRequest)?;
    let text = text.strip_suffix("\r\n\r\n").unwrap_or(text);
    let mut lines = text.split("\r\n");
    let req = lines.next().ok_or(Reject::BadRequest)?;
    let mut parts = req.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Reject::BadRequest);
    };
    if !version.starts_with("HTTP/1.") {
        return Err(Reject::BadRequest);
    }
    let is_head = match method {
        "GET" => false,
        "HEAD" => true,
        _ => return Err(Reject::MethodNotAllowed),
    };
    let mut host: Option<&str> = None;
    for l in lines {
        if l.is_empty() {
            break;
        }
        let (name, value) = l.split_once(':').ok_or(Reject::BadRequest)?;
        if name.is_empty() || name.contains(' ') {
            return Err(Reject::BadRequest);
        }
        let value = value.trim();
        if name.eq_ignore_ascii_case("host") {
            if host.is_some() {
                return Err(Reject::BadRequest);
            }
            host = Some(value);
        } else if name.eq_ignore_ascii_case("content-length") {
            if value != "0" {
                return Err(Reject::BadRequest);
            }
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(Reject::BadRequest);
        }
    }
    let host = host.ok_or(Reject::BadRequest)?;
    if !host_ok(host) {
        return Err(Reject::WrongHost);
    }
    if target.contains('%') || target.contains("..") || token.is_empty() {
        return Err(Reject::NotFound);
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let rest = path
        .strip_prefix('/')
        .and_then(|p| p.strip_prefix(token))
        .and_then(|p| p.strip_prefix('/'))
        .ok_or(Reject::NotFound)?;
    let r = match rest {
        "" | "index.html" => Route::Page,
        "app.js" => Route::Script,
        "app.css" => Route::Style,
        "board.json" => Route::Board,
        "snapshot.json" => {
            let mut since = None;
            let mut wait_ms = 0;
            for kv in query.split('&').filter(|kv| !kv.is_empty()) {
                let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
                match k {
                    "since" if !v.is_empty() => since = Some(v.to_string()),
                    "wait_ms" => {
                        wait_ms = v
                            .parse::<u64>()
                            .map_err(|_| Reject::BadRequest)?
                            .min(MAX_WAIT_MS)
                    }
                    _ => {}
                }
            }
            Route::Snapshot { since, wait_ms }
        }
        s => {
            if let Some(k) = s
                .strip_prefix("sheet/")
                .and_then(|x| x.strip_suffix(".svg"))
                .and_then(sheet_key)
            {
                Route::Sheet(k)
            } else if let Some((b, side)) = s
                .strip_prefix("pcb/")
                .and_then(|x| x.strip_suffix(".svg"))
                .and_then(pcb_key)
            {
                Route::Pcb(b, side)
            } else {
                return Err(Reject::NotFound);
            }
        }
    };
    Ok((r, is_head))
}

/// One reply: status line, the headers of D10 on every reply, and the
/// body (none for `HEAD`).
fn reply(
    status: (u16, &str),
    ctype: &str,
    body: &[u8],
    head_only: bool,
    extra: &[(&str, &str)],
) -> Vec<u8> {
    let mut h = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
         Referrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\n\
         Content-Security-Policy: {CSP}\r\nConnection: close\r\n",
        status.0,
        status.1,
        body.len()
    );
    for (k, v) in extra {
        h.push_str(&format!("{k}: {v}\r\n"));
    }
    h.push_str("\r\n");
    let mut out = h.into_bytes();
    if !head_only {
        out.extend_from_slice(body);
    }
    out
}

fn reject(r: Reject, head_only: bool) -> Vec<u8> {
    let (code, text) = r.status();
    let body = format!("{code} {text}\n");
    let allow: &[(&str, &str)] = if r == Reject::MethodNotAllowed {
        &[("Allow", "GET, HEAD")]
    } else {
        &[]
    };
    reply(
        (code, text),
        "text/plain; charset=utf-8",
        body.as_bytes(),
        head_only,
        allow,
    )
}

/// What the handlers serve: built once at startup, then read-only, and the
/// three cells they read.
pub struct State {
    pub token: String,
    pub board_json: String,
    /// Route key ("main/4": a board and a page's key) -> SVG.
    pub sheets: std::collections::BTreeMap<String, String>,
    /// Route key ("main/top": a board and a side) -> the layout's SVG
    /// (ADR-017 Amendment 3).
    pub layouts: std::collections::BTreeMap<String, String>,
    pub map: InspectMap,
    pub symbols: crate::image::Symbols,
    pub pin_names: Vec<String>,
    pub quantum_ns: u64,
    pub kernel: Arc<Mutex<KernelView>>,
    pub stop: Option<SharedStopView>,
    pub cpu: Option<Arc<Mutex<CpuInspect>>>,
    pub gdb: Option<Arc<Mutex<GdbStatus>>>,
    /// Set by shutdown: waiting handlers reply at once.
    pub stopping: AtomicBool,
    /// Replies written.
    pub answered: AtomicU64,
}

impl State {
    /// The snapshot and its version, from one consistent read.
    fn snapshot(&self) -> (String, String) {
        let c = snapshot::read_cells(&self.kernel, self.stop.as_deref(), self.cpu.as_deref());
        let mark = self
            .gdb
            .as_ref()
            .and_then(|g| g.lock().unwrap_or_else(|e| e.into_inner()).first.clone());
        let v = snapshot::version(&c);
        let j = snapshot::snapshot(
            &self.map,
            &c,
            &self.pin_names,
            self.quantum_ns,
            mark.as_deref(),
            &self.symbols,
        );
        (j.to_canonical(), v)
    }

    /// The current version alone, for the long-poll: the three counters,
    /// no clone of a cell (the full read runs once the wait ends).
    fn version(&self) -> String {
        snapshot::version_now(&self.kernel, self.stop.as_deref(), self.cpu.as_deref())
    }

    fn ended(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
            || self.kernel.lock().unwrap_or_else(|e| e.into_inner()).ended
    }
}

/// The response to one routed request.
pub(super) fn respond(st: &State, r: Route, head_only: bool) -> Vec<u8> {
    let ok = (200, "OK");
    match r {
        Route::Page => reply(
            ok,
            "text/html; charset=utf-8",
            INDEX_HTML.as_bytes(),
            head_only,
            &[],
        ),
        Route::Script => reply(
            ok,
            "text/javascript; charset=utf-8",
            APP_JS.as_bytes(),
            head_only,
            &[],
        ),
        Route::Style => reply(
            ok,
            "text/css; charset=utf-8",
            APP_CSS.as_bytes(),
            head_only,
            &[],
        ),
        Route::Board => reply(
            ok,
            "application/json; charset=utf-8",
            st.board_json.as_bytes(),
            head_only,
            &[],
        ),
        Route::Sheet(k) => match st.sheets.get(&k) {
            Some(svg) => reply(
                ok,
                "image/svg+xml; charset=utf-8",
                svg.as_bytes(),
                head_only,
                &[],
            ),
            None => reject(Reject::NotFound, head_only),
        },
        Route::Pcb(b, side) => match st.layouts.get(&format!("{b}/{side}")) {
            Some(svg) => reply(
                ok,
                "image/svg+xml; charset=utf-8",
                svg.as_bytes(),
                head_only,
                &[],
            ),
            None => reject(Reject::NotFound, head_only),
        },
        Route::Snapshot { since, wait_ms } => {
            // The long-poll: with `since` equal to the current version,
            // read again every 20 ms until it changes, `wait_ms` passes or
            // the run ends.
            let deadline = Instant::now() + Duration::from_millis(wait_ms);
            if let Some(s) = &since {
                while st.version() == *s && Instant::now() < deadline && !st.ended() {
                    std::thread::sleep(POLL);
                }
            }
            let (body, v) = st.snapshot();
            reply(
                ok,
                "application/json; charset=utf-8",
                body.as_bytes(),
                head_only,
                &[("X-Bb-Version", &v)],
            )
        }
    }
}

/// Read one request head (up to the blank line) from `s`.
fn read_head(s: &mut TcpStream) -> Result<Vec<u8>, Option<Reject>> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        let n = s.read(&mut chunk).map_err(|_| None)?;
        if n == 0 {
            return Err(if buf.is_empty() {
                None
            } else {
                Some(Reject::BadRequest)
            });
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            buf.truncate(i + 4);
            if buf.len() > MAX_HEAD {
                return Err(Some(Reject::TooLarge));
            }
            return Ok(buf);
        }
        if buf.len() > MAX_HEAD {
            return Err(Some(Reject::TooLarge));
        }
    }
}

/// One connection: one request, one reply, close.
fn handle(mut s: TcpStream, st: &State) {
    let _ = s.set_read_timeout(Some(READ_TIMEOUT));
    let _ = s.set_write_timeout(Some(WRITE_TIMEOUT));
    let out = match read_head(&mut s) {
        Ok(head) => {
            let is_head = head.starts_with(b"HEAD ");
            match route(&head, &st.token) {
                Ok((r, h)) => respond(st, r, h),
                Err(r) => reject(r, is_head),
            }
        }
        Err(Some(r)) => reject(r, false),
        Err(None) => return,
    };
    if s.write_all(&out).is_ok() {
        st.answered.fetch_add(1, Ordering::SeqCst);
    }
    let _ = s.flush();
    let _ = s.shutdown(Shutdown::Write);
}

/// The running server.
pub struct Server {
    port: u16,
    state: Arc<State>,
    accept: Option<JoinHandle<()>>,
}

impl Server {
    /// Start the accept thread on `listener` (already bound to 127.0.0.1).
    pub fn start(listener: TcpListener, state: Arc<State>) -> Result<Server, String> {
        let port = listener
            .local_addr()
            .map_err(|e| format!("inspector listener: {e}"))?
            .port();
        let st = state.clone();
        let accept = std::thread::Builder::new()
            .name("bb-inspect-listen".into())
            .spawn(move || accept_loop(listener, st))
            .map_err(|e| format!("inspector: start the accept thread: {e}"))?;
        Ok(Server {
            port,
            state,
            accept: Some(accept),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Stop: set the flag, connect once to unblock `accept`, join the
    /// accept thread (which gives the handlers at most 1 s, then closes
    /// their sockets and joins them). The number of replies written.
    pub fn shutdown(&mut self) -> u64 {
        self.state.stopping.store(true, Ordering::SeqCst);
        if let Some(a) = self.accept.take() {
            let _ = TcpStream::connect_timeout(
                &SocketAddr::from(([127, 0, 0, 1], self.port)),
                Duration::from_millis(200),
            );
            let _ = a.join();
        }
        self.state.answered.load(Ordering::SeqCst)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn accept_loop(listener: TcpListener, st: Arc<State>) {
    let mut handlers: Vec<(JoinHandle<()>, TcpStream)> = Vec::new();
    for conn in listener.incoming() {
        if st.stopping.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = conn else { continue };
        // Reap the finished handlers.
        let (done, running): (Vec<_>, Vec<_>) =
            handlers.into_iter().partition(|(h, _)| h.is_finished());
        handlers = running;
        for (h, _) in done {
            let _ = h.join();
        }
        if handlers.len() >= MAX_HANDLERS {
            let mut s = stream;
            let _ = s.set_write_timeout(Some(Duration::from_millis(250)));
            if s.write_all(&reject(Reject::Busy, false)).is_ok() {
                st.answered.fetch_add(1, Ordering::SeqCst);
            }
            let _ = s.shutdown(Shutdown::Both);
            continue;
        }
        let Ok(watch) = stream.try_clone() else {
            continue;
        };
        let s2 = st.clone();
        if let Ok(h) = std::thread::Builder::new()
            .name("bb-inspect-http".into())
            .spawn(move || handle(stream, &s2))
        {
            handlers.push((h, watch));
        }
    }
    drop(listener);
    let until = Instant::now() + GRACE;
    while handlers.iter().any(|(h, _)| !h.is_finished()) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    for (h, s) in handlers {
        let _ = s.shutdown(Shutdown::Both);
        let _ = h.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "0123456789abcdef0123456789abcdef";

    fn req(line: &str, headers: &[&str]) -> Vec<u8> {
        let mut s = format!("{line}\r\n");
        for h in headers {
            s.push_str(h);
            s.push_str("\r\n");
        }
        s.push_str("\r\n");
        s.into_bytes()
    }

    fn get(path: &str, host: &str) -> Result<(Route, bool), Reject> {
        route(
            &req(&format!("GET {path} HTTP/1.1"), &[&format!("Host: {host}")]),
            T,
        )
    }

    /// ADR-017 G1: the request parser and router on canned requests.
    #[test]
    fn routes() {
        let h = "127.0.0.1:8080";
        assert_eq!(get(&format!("/{T}/"), h), Ok((Route::Page, false)));
        assert_eq!(
            get(&format!("/{T}/index.html"), h),
            Ok((Route::Page, false))
        );
        assert_eq!(get(&format!("/{T}/app.js"), h), Ok((Route::Script, false)));
        assert_eq!(get(&format!("/{T}/app.css"), h), Ok((Route::Style, false)));
        assert_eq!(
            get(&format!("/{T}/board.json"), h),
            Ok((Route::Board, false))
        );
        assert_eq!(
            get(&format!("/{T}/sheet/main/5.svg"), h),
            Ok((Route::Sheet("main/5".into()), false))
        );
        // ADR-017 Amendment 3: a layout's two views.
        assert_eq!(
            get(&format!("/{T}/pcb/main/top.svg"), h),
            Ok((Route::Pcb("main".into(), "top".into()), false))
        );
        assert_eq!(
            get(&format!("/{T}/pcb/base-2/bottom.svg"), h),
            Ok((Route::Pcb("base-2".into(), "bottom".into()), false))
        );
        assert_eq!(
            route(
                &req(
                    &format!("HEAD /{T}/pcb/main/bottom.svg HTTP/1.1"),
                    &["Host: localhost"]
                ),
                T
            ),
            Ok((Route::Pcb("main".into(), "bottom".into()), true))
        );
        assert_eq!(
            get(&format!("/{T}/snapshot.json"), h),
            Ok((
                Route::Snapshot {
                    since: None,
                    wait_ms: 0
                },
                false
            ))
        );
        assert_eq!(
            get(&format!("/{T}/snapshot.json?since=12.3.4&wait_ms=99999"), h),
            Ok((
                Route::Snapshot {
                    since: Some("12.3.4".into()),
                    wait_ms: MAX_WAIT_MS
                },
                false
            ))
        );
        assert_eq!(
            route(
                &req(
                    &format!("HEAD /{T}/board.json HTTP/1.1"),
                    &["Host: localhost"]
                ),
                T
            ),
            Ok((Route::Board, true))
        );
        // Unknown routes, sheet paths that are not one board and one page,
        // the directory without its slash.
        for p in [
            format!("/{T}/other"),
            format!("/{T}/sheet/main.svg"),
            format!("/{T}/sheet/main/5/6.svg"),
            format!("/{T}/sheet//5.svg"),
            // Layout paths: an unknown side, a side in another case, a
            // board that is not a plain name, a missing or an extra part,
            // another extension, and a sheet path under pcb/.
            format!("/{T}/pcb/main/left.svg"),
            format!("/{T}/pcb/main/Top.svg"),
            format!("/{T}/pcb/main/top.png"),
            format!("/{T}/pcb/main/top"),
            format!("/{T}/pcb/main.svg"),
            format!("/{T}/pcb//top.svg"),
            format!("/{T}/pcb/ma:in/top.svg"),
            format!("/{T}/pcb/main/top/x.svg"),
            format!("/{T}/pcb/main/top.svg/"),
            format!("/{T}/pcb/top.svg"),
            format!("/{T}/sheet/main/top/x.svg"),
            "/pcb/main/top.svg".to_string(),
            format!("/{T}/board.json/"),
            format!("/{T}"),
            "/".to_string(),
        ] {
            assert_eq!(get(&p, h), Err(Reject::NotFound), "{p}");
        }
    }

    /// The token, `%` and `..`: every miss is the same 404.
    #[test]
    fn token_and_traversal() {
        let h = "127.0.0.1";
        assert_eq!(get("/board.json", h), Err(Reject::NotFound));
        assert_eq!(
            get("/0123456789abcdef0123456789abcdee/board.json", h),
            Err(Reject::NotFound)
        );
        assert_eq!(get(&format!("/x{T}/board.json"), h), Err(Reject::NotFound));
        assert_eq!(
            get(&format!("/{T}/%2e%2e/board.json"), h),
            Err(Reject::NotFound)
        );
        assert_eq!(
            get(&format!("/{T}/../{T}/board.json"), h),
            Err(Reject::NotFound)
        );
        assert_eq!(
            get(&format!("/{T}/sheet/..%2f/1.svg"), h),
            Err(Reject::NotFound)
        );
        assert_eq!(
            get(&format!("/{T}/pcb/..%2fmain/top.svg"), h),
            Err(Reject::NotFound)
        );
        assert_eq!(
            get(&format!("/{T}/pcb/../top.svg"), h),
            Err(Reject::NotFound)
        );
        assert_eq!(
            get(&format!("/{T}/snapshot.json?since=%41"), h),
            Err(Reject::NotFound)
        );
        assert_eq!(
            route(&req("GET /x/ HTTP/1.1", &["Host: localhost"]), ""),
            Err(Reject::NotFound)
        );
    }

    /// `Host`: the host name only, with any port or none; `[::1]`; a
    /// foreign name (DNS rebinding) is 421.
    #[test]
    fn host_names() {
        let p = format!("/{T}/");
        for h in [
            "127.0.0.1",
            "127.0.0.1:1",
            "localhost",
            "LOCALHOST:65535",
            "localhost:3000",
            "[::1]",
            "[::1]:9000",
        ] {
            assert_eq!(get(&p, h), Ok((Route::Page, false)), "{h}");
        }
        for h in [
            "evil.example",
            "evil.example:80",
            "127.0.0.2",
            "localhost.evil.example",
            "[::2]:80",
            "localhost:x",
            "[::1]x",
            "localhost:123456",
            "",
        ] {
            assert_eq!(get(&p, h), Err(Reject::WrongHost), "{h}");
        }
        // No Host, or two: 400.
        assert_eq!(
            route(&req(&format!("GET {p} HTTP/1.1"), &[]), T),
            Err(Reject::BadRequest)
        );
        assert_eq!(
            route(
                &req(
                    &format!("GET {p} HTTP/1.1"),
                    &["Host: localhost", "Host: localhost"]
                ),
                T
            ),
            Err(Reject::BadRequest)
        );
    }

    /// Methods, bodies, malformed heads and sizes.
    #[test]
    fn methods_bodies_and_sizes() {
        let p = format!("/{T}/board.json");
        for m in ["POST", "PUT", "DELETE", "OPTIONS", "PATCH", "get"] {
            assert_eq!(
                route(&req(&format!("{m} {p} HTTP/1.1"), &["Host: localhost"]), T),
                Err(Reject::MethodNotAllowed),
                "{m}"
            );
        }
        // A POST is refused for its method before its body.
        assert_eq!(
            route(
                &req(
                    &format!("POST {p} HTTP/1.1"),
                    &["Host: localhost", "Content-Length: 3"]
                ),
                T
            ),
            Err(Reject::MethodNotAllowed)
        );
        assert_eq!(
            route(
                &req(
                    &format!("GET {p} HTTP/1.1"),
                    &["Host: localhost", "Content-Length: 3"]
                ),
                T
            ),
            Err(Reject::BadRequest)
        );
        assert_eq!(
            route(
                &req(
                    &format!("GET {p} HTTP/1.1"),
                    &["Host: localhost", "Content-Length: 0"]
                ),
                T
            ),
            Ok((Route::Board, false))
        );
        assert_eq!(
            route(
                &req(
                    &format!("GET {p} HTTP/1.1"),
                    &["Host: localhost", "Transfer-Encoding: chunked"]
                ),
                T
            ),
            Err(Reject::BadRequest)
        );
        for bad in [
            "GET",
            &format!("GET {p}"),
            &format!("GET {p} HTTP/2"),
            &format!("GET  {p} HTTP/1.1"),
            &format!("GET {p} HTTP/1.1 x"),
        ] {
            assert_eq!(
                route(&req(bad, &["Host: localhost"]), T),
                Err(Reject::BadRequest),
                "{bad}"
            );
        }
        assert_eq!(
            route(&req(&format!("GET {p} HTTP/1.1"), &["Host localhost"]), T),
            Err(Reject::BadRequest)
        );
        assert_eq!(
            route(
                &req(
                    &format!("GET /{T}/snapshot.json?wait_ms=x HTTP/1.1"),
                    &["Host: localhost"]
                ),
                T
            ),
            Err(Reject::BadRequest)
        );
        let big = format!("X-Pad: {}", "a".repeat(MAX_HEAD));
        assert_eq!(
            route(
                &req(&format!("GET {p} HTTP/1.1"), &["Host: localhost", &big]),
                T
            ),
            Err(Reject::TooLarge)
        );
        assert_eq!(
            route(&[0xff, 0xfe, b'\r', b'\n'], T),
            Err(Reject::BadRequest)
        );
    }

    /// Every reply carries D10's headers, never an `Access-Control-*`
    /// header; a 405 names the allowed methods; `HEAD` has no body.
    #[test]
    fn reply_headers() {
        let r = String::from_utf8(reply(
            (200, "OK"),
            "text/css; charset=utf-8",
            b"abc",
            false,
            &[],
        ))
        .unwrap();
        for h in [
            "HTTP/1.1 200 OK\r\n",
            "Content-Type: text/css; charset=utf-8\r\n",
            "Content-Length: 3\r\n",
            "Cache-Control: no-store\r\n",
            "X-Content-Type-Options: nosniff\r\n",
            "Referrer-Policy: no-referrer\r\n",
            "Cross-Origin-Resource-Policy: same-origin\r\n",
            "Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; \
             img-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; \
             frame-ancestors 'none'\r\n",
            "Connection: close\r\n",
        ] {
            assert!(r.contains(h), "{h:?} in {r}");
        }
        assert!(r.ends_with("\r\n\r\nabc"));
        assert!(!r.to_ascii_lowercase().contains("access-control"));
        let h = String::from_utf8(reply((200, "OK"), "text/css", b"abc", true, &[])).unwrap();
        assert!(h.ends_with("\r\n\r\n") && h.contains("Content-Length: 3\r\n"));
        let m = String::from_utf8(reject(Reject::MethodNotAllowed, false)).unwrap();
        assert!(m.starts_with("HTTP/1.1 405 ") && m.contains("Allow: GET, HEAD\r\n"));
        for (r, code) in [
            (Reject::BadRequest, "400"),
            (Reject::NotFound, "404"),
            (Reject::WrongHost, "421"),
            (Reject::TooLarge, "431"),
            (Reject::Busy, "503"),
        ] {
            let t = String::from_utf8(reject(r, false)).unwrap();
            assert!(t.starts_with(&format!("HTTP/1.1 {code} ")), "{t}");
        }
    }

    /// The page's assets have no inline script or style (the CSP forbids
    /// them) and load nothing from another origin.
    #[test]
    fn page_assets_are_self_contained() {
        assert!(INDEX_HTML.contains("<script src=\"app.js\""));
        assert!(INDEX_HTML.contains("href=\"app.css\""));
        let lower = INDEX_HTML.to_ascii_lowercase();
        assert_eq!(lower.matches("<script").count(), 1, "one external script");
        assert!(!lower.contains("<style"));
        assert!(!lower.contains(" style="));
        // No inline event handler (`on<name>=`).
        for (i, _) in lower.match_indices(" on") {
            let rest = &lower[i + 3..];
            let n = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
            assert!(!rest[n..].starts_with('='), "an inline handler at {i}");
        }
        for a in [INDEX_HTML, APP_JS, APP_CSS] {
            assert!(!a.contains("http://") && !a.contains("https://"));
            assert!(!a.contains("innerHTML") && !a.contains("eval("));
        }
    }
}
