//! Minimal client for Renode's External Control API (protocol version 0).
//!
//! This is a Rust port of the parts of the reference C client shipped with
//! Renode 1.17.0 in `tools/external_control_client/lib/{connection.c,
//! renode_api.c,common.h}` that the CPU engine needs. Wire format, all
//! little-endian, all structs packed:
//!
//! ```text
//! envelope : u16 id, u32 size, then `size` payload bytes
//!            id bit 15 tells which side's request counter the id comes
//!            from, *not* the kind of message: Renode stamps it per handler
//!            thread (`CommunicationHandler`), so a server-initiated event
//!            can carry e.g. 0x8001 (ADR-003 Context fact 7).
//! payload  : u16 command, u8 type, then command data
//!            type: 0 request, 1 event request, 2 success, 3 invalid command, 4 error
//!            Messages are classified by this type (ADR-003 D1.3): 0 and 1
//!            are server requests the client must answer; 2, 3 and 4 answer
//!            the client's outstanding request.
//! commands : 0 CHECK_VERSION(u32 version = 0)
//!            1 RUN_FOR(u64 ns)                     -> success when the run is done
//!            2 GET_TIME(u64 ignored)               -> u64 ns
//!            3 GET_MACHINE(u32 len, name)          -> i32 machine descriptor
//!            5 GPIO instance(i32 -1, i32 md, u32 len, name) -> i32 gpio descriptor
//!            5 GPIO op(i32 gpio, i8 op, i32 pin [, ...])
//!                op 0 GET_STATE                    -> u8 state
//!                op 1 SET_STATE + u8 state
//!                op 2 REGISTER_EVENT + i32 event descriptor
//!            6 SYSTEM_BUS instance(i32 -1, i32 md, u32 len, name) -> i32 bus descriptor
//!            6 SYSTEM_BUS op(i32 bus, u8 op, u8 width, u64 address, u32 count [, data])
//!                op 0 READ                         -> count * width bytes
//!                op 1 WRITE + count * width bytes
//!                width 4 = double word (`SystemBus.cs`, `renode_api.c`)
//!            7 TIME_ELAPSED_CALLBACK(i32 callback id) -> success (the held
//!                drive's registration, ADR-003 Amendment 13)
//! events   : type 1, command 5: i32 event descriptor, u64 time_ns, u8 state,
//!            7 padding bytes (the C struct `renode_gpio_event_data_t`).
//!            The client must answer each with (command, success) under the
//!            same envelope id.
//!            type 1, command 7: i32 callback id, u64 time_ns (packed), the
//!            hold of the held drive at a master sync point; Renode waits in
//!            it until the client answers (command 7, success) under the
//!            same envelope id ([`Client::next_held`], [`Client::ack_hold`]).
//! ```
//!
//! Renode's `renode_time_t` is an integer number of nanoseconds: the C client's
//! `renode_create_time(v, TU_NANOSECONDS)` multiplies by 1, and running for
//! 1 ns then reading the time returns 1 (verified against Renode 1.17.0).
//!
//! Since ADR-015 D5 (Phase 2 H3) Renode is the *socket* client
//! (`CreateExternalControlClient`, see [`crate::ec`]) and `bb` listens, but
//! `bb` still sends every request ([`Client::accept_reverse`],
//! [`Client::reverse`]). Renode routes an incoming message by id bit 15
//! and, in client mode, serves requests from the handler whose ids have bit
//! 15 clear, so `bb`'s request ids then have bit 15 clear; Renode's own
//! `CHECK_VERSION` and its GPIO events carry bit 15. Messages are still
//! classified by type, never by that bit.
//!
//! The client is single-threaded and synchronous: it never sends a new request
//! before the previous one has been answered, and it acknowledges GPIO events
//! inline while waiting for that answer. GPIO events therefore arrive in
//! emulation order and are returned to the caller in that order.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const CLIENT_INITIATED: u16 = 0x8000;
const PROTOCOL_VERSION: u32 = 0;

const CMD_CHECK_VERSION: u16 = 0;
const CMD_RUN_FOR: u16 = 1;
const CMD_GET_TIME: u16 = 2;
const CMD_GET_MACHINE: u16 = 3;
const CMD_ADC: u16 = 4;
const CMD_GPIO: u16 = 5;
const CMD_SYSTEM_BUS: u16 = 6;
/// `TIME_ELAPSED_CALLBACK` (Renode 1.17.0 `TimeElapsedCallbackCommand.cs`):
/// the held drive's registration and holds (ADR-003 Amendment 13).
const CMD_TIME_ELAPSED: u16 = 7;

const TYPE_REQUEST: u8 = 0;
const TYPE_EVENT_REQUEST: u8 = 1;
const TYPE_SUCCESS: u8 = 2;
const TYPE_INVALID_COMMAND: u8 = 3;
const TYPE_ERROR: u8 = 4;

const GPIO_GET_STATE: i8 = 0;
const GPIO_SET_STATE: i8 = 1;
const GPIO_REGISTER_EVENT: i8 = 2;

// ADC sub-commands (Renode 1.17.0 `ADC.cs`; `renode_api.h`
// renode_get_adc_channel_count / _value / renode_set_adc_channel_value).
const ADC_GET_CHANNEL_COUNT: u8 = 0;
const ADC_GET_CHANNEL_VALUE: u8 = 1;
const ADC_SET_CHANNEL_VALUE: u8 = 2;

const SYSBUS_READ: u8 = 0;
const SYSBUS_WRITE: u8 = 1;
const SYSBUS_WIDTH_DOUBLE_WORD: u8 = 4;

/// A GPIO state change reported by Renode while it was running.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GpioEvent {
    /// Event descriptor chosen by the client at registration.
    pub descriptor: i32,
    /// Renode virtual time of the change, in nanoseconds.
    pub time_ns: u64,
    /// New state of the pin.
    pub state: bool,
}

/// Error talking to the External Control server.
#[derive(Debug)]
pub enum ProtocolError {
    Io(io::Error),
    /// The server answered with an error or an unexpected message.
    Server(String),
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProtocolError::Io(e) => write!(f, "external control I/O: {e}"),
            ProtocolError::Server(m) => write!(f, "external control: {m}"),
        }
    }
}

impl std::error::Error for ProtocolError {}

impl From<io::Error> for ProtocolError {
    fn from(e: io::Error) -> Self {
        ProtocolError::Io(e)
    }
}

type Result<T> = std::result::Result<T, ProtocolError>;

/// Messages one External Control connection may carry before a request
/// fails with a clear error instead of crashing Renode.
///
/// Renode 1.17.0's server leaks stack on its receive thread for every
/// message it receives (`ExternalControlSocket.RxThreadBody` does
/// `stackalloc byte[Message.HeaderSize]` inside its `while(true)` loop, 16
/// bytes each after alignment), so with the default 8 MiB thread stack it
/// dies with `Stack overflow.` after about 524 000 messages on one
/// connection (523 874 measured). A new connection gets a new receive
/// thread. The engine reconnects long before this limit
/// (`RenodeConfig::ec_messages_per_connection`, ADR-004 Amendment 8).
pub const EC_MESSAGE_LIMIT: u64 = 400_000;

/// What the held drive (ADR-003 Amendment 13) receives while a chunk's
/// `RUN_FOR` is in flight ([`Client::next_held`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// Renode is held in `TimeElapsedCallbackCommand.OnSyncedState` at the
    /// master sync point `ns`, waiting for [`Client::ack_hold`]`(mid)`.
    /// Requests sent meanwhile run nested on Renode's default thread
    /// (`CommunicationHandler.HandleRequestsUntilResponse`).
    Hold { mid: u16, callback: i32, ns: u64 },
    /// The in-flight `RUN_FOR` answered: Renode has paused.
    RunForDone,
}

/// A deliberately wrong answer to a hold, the negative controls of the held
/// drive's `renode.log` check (ADR-003 Amendment 13, "Fences and rules";
/// `Fault::BadHoldAck`). Renode 1.17.0 releases a hold on the first
/// response it receives, whatever its type or id, and logs one that does
/// not match. Never used outside engine tests.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadAck {
    /// Answered with `InvalidCommand` (Renode logs it through `LogOnError`).
    InvalidCommand,
    /// Answered with `Error` (logged through `LogOnError`).
    Error,
    /// A `Success` under another id with bit 15 clear (logged by
    /// `PopFromStack`). An id with bit 15 set would hang Renode until the
    /// I/O timeout, so it is not offered.
    WrongId,
    /// Two `Success` answers: the second waits in Renode's queue and
    /// releases the next hold at once, so the run desynchronises.
    Twice,
}

/// What a [`Client`] reads and writes envelopes through: a socket, or the
/// in-process transport of the librenode trial ([`crate::inproc`]).
enum Stream {
    Tcp(TcpStream),
    Inproc(crate::inproc::Wire),
}

/// Synchronous External Control API connection.
pub struct Client {
    stream: Stream,
    /// Bit 15 of this side's request ids: set when Renode is the server
    /// ([`Client::handshake`]), clear when Renode is the client
    /// ([`Client::reverse`]).
    id_bit: u16,
    next_id: u16,
    events: Vec<GpioEvent>,
    /// Messages sent on this connection (requests and event answers): what
    /// Renode's receive thread has received.
    sent: u64,
    /// The most messages this connection sends ([`Client::set_message_limit`]):
    /// [`EC_MESSAGE_LIMIT`] unless lifted.
    limit: Option<u64>,
    /// ADR-017 D4: the grant mirror every received GPIO event goes to too.
    mirror: Option<std::sync::Arc<std::sync::Mutex<crate::CpuInspect>>>,
}

impl Client {
    fn wrap(stream: TcpStream, io_timeout: Duration, id_bit: u16) -> Result<Client> {
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(io_timeout))?;
        stream.set_write_timeout(Some(io_timeout))?;
        Ok(Client {
            stream: Stream::Tcp(stream),
            id_bit,
            next_id: 0,
            events: Vec::new(),
            sent: 0,
            limit: Some(EC_MESSAGE_LIMIT),
            mirror: None,
        })
    }

    /// Wrap a stream connected to Renode's External Control **server**
    /// (`CreateExternalControlServer`) and perform the version handshake.
    /// `bb` itself no longer uses it (ADR-015 D5); Renode-only tests do.
    pub fn handshake(stream: TcpStream, io_timeout: Duration) -> Result<Client> {
        let mut c = Client::wrap(stream, io_timeout, CLIENT_INITIATED)?;
        c.request(CMD_CHECK_VERSION, &PROTOCOL_VERSION.to_le_bytes())?;
        Ok(c)
    }

    /// Wrap a stream that Renode's External Control **client**
    /// (`CreateExternalControlClient`, ADR-015 D5) opened to `bb`'s
    /// listener, and answer the `CHECK_VERSION` request its constructor
    /// sends first (Renode's monitor waits for that answer). Renode is the
    /// client here, but `bb` still drives it: `bb` sends every request
    /// (with id bit 15 clear, which Renode 1.17.0 routes to the handler its
    /// default thread serves in client mode) and Renode answers them.
    pub fn accept_reverse(stream: TcpStream, io_timeout: Duration) -> Result<Client> {
        let mut c = Client::wrap(stream, io_timeout, 0)?;
        let (mid, body) = c.recv()?;
        if body.len() < 3 {
            return Err(ProtocolError::Server(format!(
                "short first message ({} bytes)",
                body.len()
            )));
        }
        let cmd = u16::from_le_bytes([body[0], body[1]]);
        let (rtype, data) = (body[2], &body[3..]);
        if cmd != CMD_CHECK_VERSION || rtype != TYPE_REQUEST {
            c.send(mid, &response_header(cmd, TYPE_INVALID_COMMAND))?;
            return Err(ProtocolError::Server(format!(
                "Renode's first message is command {cmd}, type {rtype}, not CHECK_VERSION"
            )));
        }
        if data != PROTOCOL_VERSION.to_le_bytes() {
            let msg = format!("Version missmatch, client version: {data:?}, server version: 0");
            let mut p = response_header(cmd, TYPE_ERROR).to_vec();
            p.extend_from_slice(msg.as_bytes());
            c.send(mid, &p)?;
            return Err(ProtocolError::Server(format!(
                "Renode's External Control protocol version {data:?} is not 0"
            )));
        }
        c.send(mid, &response_header(cmd, TYPE_SUCCESS))?;
        Ok(c)
    }

    /// Wrap a stream that Renode's client re-opened after a reconnect
    /// (`RestartConnection`, which sends nothing first) and check the
    /// protocol version with a request of `bb`'s own.
    pub fn reverse(stream: TcpStream, io_timeout: Duration) -> Result<Client> {
        let mut c = Client::wrap(stream, io_timeout, 0)?;
        c.request(CMD_CHECK_VERSION, &PROTOCOL_VERSION.to_le_bytes())?;
        Ok(c)
    }

    /// The in-process transport of the librenode trial ([`crate::inproc`]):
    /// wrap the engine's end of it and check the protocol version with a
    /// request of `bb`'s own (librenode's open sends nothing first). `bb`'s
    /// ids have bit 15 clear, as over the reverse connection; there is no
    /// message limit (no socket, no receive thread).
    pub fn inproc(wire: crate::inproc::Wire, io_timeout: Duration) -> Result<Client> {
        let mut c = Client {
            stream: Stream::Inproc(wire),
            id_bit: 0,
            next_id: 0,
            events: Vec::new(),
            sent: 0,
            limit: None,
            mirror: None,
        };
        c.set_read_timeout(Some(io_timeout))?;
        c.request(CMD_CHECK_VERSION, &PROTOCOL_VERSION.to_le_bytes())?;
        Ok(c)
    }

    /// Replace the read timeout (`None`: wait for ever). GDB mode
    /// (ADR-008 D10): a debugger-halted CPU keeps a `RUN_FOR` open for as
    /// long as the debugger holds it.
    pub fn set_read_timeout(&mut self, t: Option<Duration>) -> Result<()> {
        match &mut self.stream {
            Stream::Tcp(s) => s.set_read_timeout(t)?,
            Stream::Inproc(w) => w.set_read_timeout(t),
        }
        Ok(())
    }

    /// Close the connection (both directions). Later requests fail.
    pub fn close(&mut self) {
        match &mut self.stream {
            Stream::Tcp(s) => {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
            Stream::Inproc(w) => w.close(),
        }
    }

    /// Descriptor of the machine called `name`.
    pub fn get_machine(&mut self, name: &str) -> Result<i32> {
        let mut d = Vec::new();
        d.extend_from_slice(&(name.len() as u32).to_le_bytes());
        d.extend_from_slice(name.as_bytes());
        let r = self.request(CMD_GET_MACHINE, &d)?;
        let md = read_i32(&r, "GET_MACHINE")?;
        if md < 0 {
            return Err(ProtocolError::Server(format!(
                "invalid machine descriptor {md} for {name:?}"
            )));
        }
        Ok(md)
    }

    /// Descriptor of the GPIO controller `name` (e.g. `gpioPortA`) in machine `md`.
    pub fn get_gpio(&mut self, md: i32, name: &str) -> Result<i32> {
        let mut d = Vec::new();
        d.extend_from_slice(&(-1i32).to_le_bytes());
        d.extend_from_slice(&md.to_le_bytes());
        d.extend_from_slice(&(name.len() as u32).to_le_bytes());
        d.extend_from_slice(name.as_bytes());
        let r = self.request(CMD_GPIO, &d)?;
        read_i32(&r, "GPIO instance")
    }

    /// Current state of pin `pin` of GPIO controller `gpio`.
    pub fn gpio_get_state(&mut self, gpio: i32, pin: i32) -> Result<bool> {
        let r = self.request(CMD_GPIO, &gpio_header(gpio, GPIO_GET_STATE, pin))?;
        match r.as_slice() {
            [b] => Ok(*b != 0),
            _ => Err(ProtocolError::Server(format!(
                "GPIO GET_STATE: expected 1 byte, got {}",
                r.len()
            ))),
        }
    }

    /// Drive pin `pin` of GPIO controller `gpio` (an input from Renode's side).
    pub fn gpio_set_state(&mut self, gpio: i32, pin: i32, state: bool) -> Result<()> {
        let mut d = gpio_header(gpio, GPIO_SET_STATE, pin);
        d.push(u8::from(state));
        self.request(CMD_GPIO, &d)?;
        Ok(())
    }

    /// Ask Renode to report every state change of the pin, tagged `descriptor`.
    pub fn gpio_register_event(&mut self, gpio: i32, pin: i32, descriptor: i32) -> Result<()> {
        let mut d = gpio_header(gpio, GPIO_REGISTER_EVENT, pin);
        d.extend_from_slice(&descriptor.to_le_bytes());
        self.request(CMD_GPIO, &d)?;
        Ok(())
    }

    /// Descriptor of the ADC peripheral `name` (e.g. `adc`, an `IADC`) in
    /// machine `md`.
    pub fn get_adc(&mut self, md: i32, name: &str) -> Result<i32> {
        let mut d = Vec::new();
        d.extend_from_slice(&(-1i32).to_le_bytes());
        d.extend_from_slice(&md.to_le_bytes());
        d.extend_from_slice(&(name.len() as u32).to_le_bytes());
        d.extend_from_slice(name.as_bytes());
        let r = self.request(CMD_ADC, &d)?;
        read_i32(&r, "ADC instance")
    }

    /// Number of channels of ADC `adc`.
    pub fn adc_channel_count(&mut self, adc: i32) -> Result<i32> {
        let mut d = adc.to_le_bytes().to_vec();
        d.push(ADC_GET_CHANNEL_COUNT);
        let r = self.request(CMD_ADC, &d)?;
        read_i32(&r, "ADC channel count")
    }

    /// The value (µV) of channel `channel` of ADC `adc`.
    pub fn adc_get_value(&mut self, adc: i32, channel: i32) -> Result<u32> {
        let mut d = adc.to_le_bytes().to_vec();
        d.push(ADC_GET_CHANNEL_VALUE);
        d.extend_from_slice(&channel.to_le_bytes());
        let r = self.request(CMD_ADC, &d)?;
        let b: [u8; 4] = r.as_slice().try_into().map_err(|_| {
            ProtocolError::Server(format!("ADC get value: expected 4 bytes, got {}", r.len()))
        })?;
        Ok(u32::from_le_bytes(b))
    }

    /// Set channel `channel` of ADC `adc` to `microvolts` (the channel's
    /// default sample, `IADCExtensions.SetVoltage`).
    pub fn adc_set_value(&mut self, adc: i32, channel: i32, microvolts: u32) -> Result<()> {
        let mut d = adc.to_le_bytes().to_vec();
        d.push(ADC_SET_CHANNEL_VALUE);
        d.extend_from_slice(&channel.to_le_bytes());
        d.extend_from_slice(&microvolts.to_le_bytes());
        self.request(CMD_ADC, &d)?;
        Ok(())
    }

    /// Descriptor of the bus context `name` in machine `md` (`"sysbus"` for
    /// global, absolute-address accesses).
    pub fn get_sysbus(&mut self, md: i32, name: &str) -> Result<i32> {
        let mut d = Vec::new();
        d.extend_from_slice(&(-1i32).to_le_bytes());
        d.extend_from_slice(&md.to_le_bytes());
        d.extend_from_slice(&(name.len() as u32).to_le_bytes());
        d.extend_from_slice(name.as_bytes());
        let r = self.request(CMD_SYSTEM_BUS, &d)?;
        read_i32(&r, "SYSTEM_BUS instance")
    }

    /// Read `count` consecutive 32-bit words from `address` through bus
    /// context `bus` (double-word accesses, like `sysbus ReadDoubleWord`).
    pub fn sysbus_read_u32s(&mut self, bus: i32, address: u64, count: u32) -> Result<Vec<u32>> {
        let r = self.request(
            CMD_SYSTEM_BUS,
            &sysbus_header(bus, SYSBUS_READ, SYSBUS_WIDTH_DOUBLE_WORD, address, count),
        )?;
        if r.len() != count as usize * 4 {
            return Err(ProtocolError::Server(format!(
                "SYSTEM_BUS read: expected {} bytes, got {}",
                count as usize * 4,
                r.len()
            )));
        }
        Ok(r.as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c))
            .collect())
    }

    /// Write one 32-bit word to `address` through bus context `bus`.
    pub fn sysbus_write_u32(&mut self, bus: i32, address: u64, value: u32) -> Result<()> {
        let mut d = sysbus_header(bus, SYSBUS_WRITE, SYSBUS_WIDTH_DOUBLE_WORD, address, 1);
        d.extend_from_slice(&value.to_le_bytes());
        self.request(CMD_SYSTEM_BUS, &d)?;
        Ok(())
    }

    /// Write `values` as consecutive 32-bit words from `address` (one
    /// request; Renode performs one bus write per word, in order).
    pub fn sysbus_write_u32s(&mut self, bus: i32, address: u64, values: &[u32]) -> Result<()> {
        let count = u32::try_from(values.len())
            .map_err(|_| ProtocolError::Server("SYSTEM_BUS write: too many words".into()))?;
        let mut d = sysbus_header(bus, SYSBUS_WRITE, SYSBUS_WIDTH_DOUBLE_WORD, address, count);
        for v in values {
            d.extend_from_slice(&v.to_le_bytes());
        }
        self.request(CMD_SYSTEM_BUS, &d)?;
        Ok(())
    }

    /// Run the emulation for exactly `ns` nanoseconds of virtual time and
    /// block until Renode has paused again.
    pub fn run_for(&mut self, ns: u64) -> Result<()> {
        self.request(CMD_RUN_FOR, &ns.to_le_bytes())?;
        Ok(())
    }

    /// The held drive (ADR-003 Amendment 13): register a
    /// `TIME_ELAPSED_CALLBACK` with callback id `id`. From then on Renode
    /// holds every master sync phase inside a `RUN_FOR` until the hold is
    /// answered ([`Client::ack_hold`]). Send it only while Renode is paused,
    /// exactly once per connection: a second registration gives two holds
    /// per sync point, and a reconnect drops the registration (a new
    /// connection has a new command object with no callbacks).
    pub fn register_time_elapsed(&mut self, id: i32) -> Result<()> {
        self.request(CMD_TIME_ELAPSED, &id.to_le_bytes())?;
        Ok(())
    }

    /// The held drive: send a `RUN_FOR` of `ns` without waiting for its
    /// answer and return its request id. Until [`Client::next_held`]
    /// returns [`Held::RunForDone`], only `next_held`, [`Client::ack_hold`]
    /// and requests while a hold is open may follow.
    pub fn send_run_for(&mut self, ns: u64) -> Result<u16> {
        self.check_limit()?;
        let id = self.id_bit | self.next_id;
        self.next_id = (self.next_id + 1) & !CLIENT_INITIATED;
        let mut payload = Vec::with_capacity(11);
        payload.extend_from_slice(&CMD_RUN_FOR.to_le_bytes());
        payload.push(TYPE_REQUEST);
        payload.extend_from_slice(&ns.to_le_bytes());
        self.send(id, &payload)?;
        Ok(id)
    }

    /// The held drive: wait, while the `RUN_FOR` `run_for_id` is in flight,
    /// for the next hold or for that `RUN_FOR`'s answer. GPIO events that
    /// arrive first are recorded and answered as in [`Client::run_for`];
    /// any other server request is refused. A response that is not the
    /// in-flight `RUN_FOR`'s success is an error, never taken for the
    /// chunk's end.
    pub fn next_held(&mut self, run_for_id: u16) -> Result<Held> {
        loop {
            let (mid, body) = self.recv()?;
            if body.len() < 3 {
                return Err(ProtocolError::Server(format!(
                    "short payload ({} bytes)",
                    body.len()
                )));
            }
            let rcmd = u16::from_le_bytes([body[0], body[1]]);
            let rtype = body[2];
            let rdata = &body[3..];
            if rtype == TYPE_EVENT_REQUEST && rcmd == CMD_TIME_ELAPSED {
                // TimeElapsedEvent: i32 callback id, u64 ns (Pack = 1).
                if rdata.len() != 12 {
                    return Err(ProtocolError::Server(format!(
                        "TIME_ELAPSED event: expected 12 bytes, got {}",
                        rdata.len()
                    )));
                }
                let callback = i32::from_le_bytes(rdata[0..4].try_into().expect("4 bytes"));
                let ns = u64::from_le_bytes(rdata[4..12].try_into().expect("8 bytes"));
                return Ok(Held::Hold { mid, callback, ns });
            }
            if matches!(rtype, TYPE_REQUEST | TYPE_EVENT_REQUEST) {
                self.server_request(mid, rcmd, rtype, rdata)?;
                continue;
            }
            if mid != run_for_id || rcmd != CMD_RUN_FOR {
                return Err(ProtocolError::Server(format!(
                    "held drive: response id {mid:#06x} command {rcmd}, expected the RUN_FOR \
                     {run_for_id:#06x}"
                )));
            }
            return match rtype {
                TYPE_SUCCESS => Ok(Held::RunForDone),
                t => Err(ProtocolError::Server(format!(
                    "held drive: RUN_FOR answered with type {t}: {}",
                    String::from_utf8_lossy(rdata).trim_end_matches('\0')
                ))),
            };
        }
    }

    /// The held drive: answer the hold `mid` (`Success` of command 7 under
    /// its id); Renode leaves the sync phase. Counted against
    /// [`EC_MESSAGE_LIMIT`] like a request.
    pub fn ack_hold(&mut self, mid: u16) -> Result<()> {
        self.check_limit()?;
        self.send(mid, &response_header(CMD_TIME_ELAPSED, TYPE_SUCCESS))
    }

    /// [`Client::ack_hold`] answered wrongly on purpose (engine tests only:
    /// the `renode.log` check's negative controls, see [`BadAck`]).
    #[doc(hidden)]
    pub fn ack_hold_bad(&mut self, mid: u16, kind: BadAck) -> Result<()> {
        self.check_limit()?;
        match kind {
            BadAck::InvalidCommand => self.send(
                mid,
                &response_header(CMD_TIME_ELAPSED, TYPE_INVALID_COMMAND),
            ),
            BadAck::Error => {
                let mut p = response_header(CMD_TIME_ELAPSED, TYPE_ERROR).to_vec();
                p.extend_from_slice(b"a wrong hold answer (Fault::BadHoldAck)");
                self.send(mid, &p)
            }
            BadAck::WrongId => self.send(
                (mid ^ 0x0100) & !CLIENT_INITIATED,
                &response_header(CMD_TIME_ELAPSED, TYPE_SUCCESS),
            ),
            BadAck::Twice => {
                self.send(mid, &response_header(CMD_TIME_ELAPSED, TYPE_SUCCESS))?;
                self.send(mid, &response_header(CMD_TIME_ELAPSED, TYPE_SUCCESS))
            }
        }
    }

    /// Renode's elapsed virtual time in nanoseconds.
    pub fn get_time(&mut self) -> Result<u64> {
        // The C client sends 8 bytes here (the output buffer); the server
        // ignores their value.
        let r = self.request(CMD_GET_TIME, &0u64.to_le_bytes())?;
        let b: [u8; 8] = r.as_slice().try_into().map_err(|_| {
            ProtocolError::Server(format!("GET_TIME: expected 8 bytes, got {}", r.len()))
        })?;
        Ok(u64::from_le_bytes(b))
    }

    /// Mirror every GPIO event received into `m` too (ADR-017 D4); the
    /// only push is in `server_request`, which [`Client::run_for`] and
    /// [`Client::next_held`] both use (so both Renode drives feed it), and
    /// `restore_events` does not push.
    pub fn set_mirror(&mut self, m: Option<std::sync::Arc<std::sync::Mutex<crate::CpuInspect>>>) {
        self.mirror = m;
    }

    /// The events received and not yet taken (`take_events`), in order.
    pub fn buffered_events(&self) -> &[GpioEvent] {
        &self.events
    }

    /// GPIO events received since the last call, in arrival (emulation) order.
    pub fn take_events(&mut self) -> Vec<GpioEvent> {
        std::mem::take(&mut self.events)
    }

    /// Put `events` (taken from an earlier connection) before any received
    /// on this one, so a reconnect loses and reorders nothing.
    pub fn restore_events(&mut self, mut events: Vec<GpioEvent>) {
        events.append(&mut self.events);
        self.events = events;
    }

    /// Messages sent on this connection so far (see [`EC_MESSAGE_LIMIT`]).
    pub fn messages_sent(&self) -> u64 {
        self.sent
    }

    /// Replace this connection's message limit (`None`: no limit). The
    /// default is [`EC_MESSAGE_LIMIT`], for Renode 1.17.0's receive-thread
    /// stack leak; the engine lifts it on a Renode without the leak
    /// ([`crate::version::message_limit`], the 1.17.1 trial).
    pub fn set_message_limit(&mut self, limit: Option<u64>) {
        self.limit = limit;
    }

    /// Refuse to send past the message limit ([`EC_MESSAGE_LIMIT`] by
    /// default) on this connection.
    fn check_limit(&self) -> Result<()> {
        if self.limit.is_some_and(|l| self.sent >= l) {
            return Err(ProtocolError::Server(format!(
                "{} messages sent on one connection: Renode 1.17.0's External Control \
                 server leaks receive-thread stack per message and crashes after about \
                 524 000, so no more are sent (the engine reconnects before this, \
                 ADR-004 Amendment 8)",
                self.sent
            )));
        }
        Ok(())
    }

    fn request(&mut self, cmd: u16, data: &[u8]) -> Result<Vec<u8>> {
        self.check_limit()?;
        let id = self.id_bit | self.next_id;
        self.next_id = (self.next_id + 1) & !CLIENT_INITIATED;
        let mut payload = Vec::with_capacity(3 + data.len());
        payload.extend_from_slice(&cmd.to_le_bytes());
        payload.push(TYPE_REQUEST);
        payload.extend_from_slice(data);
        self.send(id, &payload)?;
        loop {
            let (mid, body) = self.recv()?;
            if body.len() < 3 {
                return Err(ProtocolError::Server(format!(
                    "short payload ({} bytes)",
                    body.len()
                )));
            }
            let rcmd = u16::from_le_bytes([body[0], body[1]]);
            let rtype = body[2];
            let rdata = &body[3..];
            // Classify by message type, never by id bit 15 (ADR-003 D1.3):
            // Renode can stamp its own event requests with bit 15 set.
            if matches!(rtype, TYPE_REQUEST | TYPE_EVENT_REQUEST) {
                self.server_request(mid, rcmd, rtype, rdata)?;
                continue;
            }
            if mid != id {
                return Err(ProtocolError::Server(format!(
                    "response id {mid:#06x} does not match request id {id:#06x}"
                )));
            }
            if rcmd != cmd {
                return Err(ProtocolError::Server(format!(
                    "response for command {rcmd}, expected {cmd}"
                )));
            }
            return match rtype {
                TYPE_SUCCESS => Ok(rdata.to_vec()),
                TYPE_INVALID_COMMAND => Err(ProtocolError::Server(format!(
                    "command {cmd} rejected as invalid"
                ))),
                TYPE_ERROR => Err(ProtocolError::Server(format!(
                    "command {cmd} failed: {}",
                    String::from_utf8_lossy(rdata).trim_end_matches('\0')
                ))),
                t => Err(ProtocolError::Server(format!(
                    "unexpected message type {t} in response to command {cmd}"
                ))),
            };
        }
    }

    fn server_request(&mut self, mid: u16, cmd: u16, rtype: u8, data: &[u8]) -> Result<()> {
        if rtype != TYPE_EVENT_REQUEST || cmd != CMD_GPIO {
            // Answer like the C client does for anything it cannot service.
            self.send(mid, &response_header(cmd, TYPE_INVALID_COMMAND))?;
            return Err(ProtocolError::Server(format!(
                "unexpected server request: command {cmd}, type {rtype}"
            )));
        }
        // i32 descriptor, u64 time, u8 state (+ struct padding).
        if data.len() < 13 {
            return Err(ProtocolError::Server(format!(
                "GPIO event: expected at least 13 bytes, got {}",
                data.len()
            )));
        }
        let descriptor = i32::from_le_bytes(data[0..4].try_into().expect("4 bytes"));
        let time_ns = u64::from_le_bytes(data[4..12].try_into().expect("8 bytes"));
        let state = data[12] != 0;
        let ev = GpioEvent {
            descriptor,
            time_ns,
            state,
        };
        if let Some(m) = &self.mirror {
            let mut v = m.lock().unwrap_or_else(|e| e.into_inner());
            v.events.push(ev);
            v.seq += 1;
        }
        self.events.push(ev);
        self.send(mid, &response_header(cmd, TYPE_SUCCESS))
    }

    fn send(&mut self, id: u16, payload: &[u8]) -> Result<()> {
        match &mut self.stream {
            Stream::Tcp(stream) => {
                let mut buf = Vec::with_capacity(6 + payload.len());
                buf.extend_from_slice(&id.to_le_bytes());
                buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
                buf.extend_from_slice(payload);
                stream.write_all(&buf)?;
            }
            Stream::Inproc(w) => w.send(id, payload)?,
        }
        self.sent += 1;
        Ok(())
    }

    fn recv(&mut self) -> Result<(u16, Vec<u8>)> {
        let stream = match &mut self.stream {
            Stream::Tcp(s) => s,
            Stream::Inproc(w) => return Ok(w.recv()?),
        };
        let mut env = [0u8; 6];
        stream.read_exact(&mut env)?;
        let id = u16::from_le_bytes([env[0], env[1]]);
        let size = u32::from_le_bytes([env[2], env[3], env[4], env[5]]) as usize;
        let mut body = vec![0u8; size];
        stream.read_exact(&mut body)?;
        Ok((id, body))
    }
}

fn gpio_header(gpio: i32, op: i8, pin: i32) -> Vec<u8> {
    let mut d = Vec::with_capacity(13);
    d.extend_from_slice(&gpio.to_le_bytes());
    d.extend_from_slice(&op.to_le_bytes());
    d.extend_from_slice(&pin.to_le_bytes());
    d
}

fn sysbus_header(bus: i32, op: u8, width: u8, address: u64, count: u32) -> Vec<u8> {
    let mut d = Vec::with_capacity(18);
    d.extend_from_slice(&bus.to_le_bytes());
    d.push(op);
    d.push(width);
    d.extend_from_slice(&address.to_le_bytes());
    d.extend_from_slice(&count.to_le_bytes());
    d
}

fn response_header(cmd: u16, rtype: u8) -> [u8; 3] {
    let c = cmd.to_le_bytes();
    [c[0], c[1], rtype]
}

fn read_i32(r: &[u8], what: &str) -> Result<i32> {
    let b: [u8; 4] = r
        .try_into()
        .map_err(|_| ProtocolError::Server(format!("{what}: expected 4 bytes, got {}", r.len())))?;
    Ok(i32::from_le_bytes(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpio_header_layout_is_packed() {
        // i32 id, i8 op, i32 pin = 9 bytes, like the packed C struct.
        assert_eq!(
            gpio_header(3, GPIO_REGISTER_EVENT, 5),
            vec![3, 0, 0, 0, 2, 5, 0, 0, 0]
        );
    }

    #[test]
    fn response_header_layout() {
        assert_eq!(response_header(CMD_GPIO, TYPE_SUCCESS), [5, 0, 2]);
    }

    fn frame(id: u16, cmd: u16, rtype: u8, data: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&id.to_le_bytes());
        b.extend_from_slice(&(3 + data.len() as u32).to_le_bytes());
        b.extend_from_slice(&cmd.to_le_bytes());
        b.push(rtype);
        b.extend_from_slice(data);
        b
    }

    fn read_frame(s: &mut TcpStream) -> Vec<u8> {
        let mut env = [0u8; 6];
        s.read_exact(&mut env).unwrap();
        let size = u32::from_le_bytes(env[2..6].try_into().unwrap()) as usize;
        let mut body = vec![0u8; size];
        s.read_exact(&mut body).unwrap();
        let mut all = env.to_vec();
        all.extend(body);
        all
    }

    /// ADR-003 D1.3 gate: replay a server byte stream in which a GPIO event
    /// carries id 0x8001, which is also the id of the client's outstanding
    /// RUN_FOR. Classifying by id bit 15 would take the event for the
    /// RUN_FOR response (and fail on the command mismatch); classifying by
    /// message type acknowledges it as an event and then accepts the real
    /// response. Also checks the SYSTEM_BUS read/write wire format.
    #[test]
    fn event_with_bit15_id_is_classified_by_type() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            // CHECK_VERSION, id 0x8000.
            assert_eq!(
                read_frame(&mut s),
                frame(0x8000, CMD_CHECK_VERSION, TYPE_REQUEST, &[0, 0, 0, 0])
            );
            s.write_all(&frame(0x8000, CMD_CHECK_VERSION, TYPE_SUCCESS, &[]))
                .unwrap();
            // RUN_FOR(10 us), id 0x8001.
            assert_eq!(
                read_frame(&mut s),
                frame(0x8001, CMD_RUN_FOR, TYPE_REQUEST, &10_000u64.to_le_bytes())
            );
            // A GPIO event stamped 0x8001 (bit 15 set), as Renode's own
            // handler threads can produce.
            let mut ev = Vec::new();
            ev.extend_from_slice(&7i32.to_le_bytes());
            ev.extend_from_slice(&1234u64.to_le_bytes());
            ev.push(1);
            ev.extend_from_slice(&[0u8; 7]);
            s.write_all(&frame(0x8001, CMD_GPIO, TYPE_EVENT_REQUEST, &ev))
                .unwrap();
            // The client must acknowledge it under the same id ...
            assert_eq!(
                read_frame(&mut s),
                frame(0x8001, CMD_GPIO, TYPE_SUCCESS, &[])
            );
            // ... and then take the real RUN_FOR response.
            s.write_all(&frame(0x8001, CMD_RUN_FOR, TYPE_SUCCESS, &[]))
                .unwrap();
            // SYSTEM_BUS read of 2 double words at 0x5FFF0000 via bus 3.
            let mut rd = Vec::new();
            rd.extend_from_slice(&3i32.to_le_bytes());
            rd.extend_from_slice(&[SYSBUS_READ, 4]);
            rd.extend_from_slice(&0x5FFF_0000u64.to_le_bytes());
            rd.extend_from_slice(&2u32.to_le_bytes());
            assert_eq!(
                read_frame(&mut s),
                frame(0x8002, CMD_SYSTEM_BUS, TYPE_REQUEST, &rd)
            );
            let mut words = 0xDEAD_BEEFu32.to_le_bytes().to_vec();
            words.extend_from_slice(&42u32.to_le_bytes());
            s.write_all(&frame(0x8002, CMD_SYSTEM_BUS, TYPE_SUCCESS, &words))
                .unwrap();
            // SYSTEM_BUS write of one double word.
            let mut wr = Vec::new();
            wr.extend_from_slice(&3i32.to_le_bytes());
            wr.extend_from_slice(&[SYSBUS_WRITE, 4]);
            wr.extend_from_slice(&0x2000_1000u64.to_le_bytes());
            wr.extend_from_slice(&1u32.to_le_bytes());
            wr.extend_from_slice(&5u32.to_le_bytes());
            assert_eq!(
                read_frame(&mut s),
                frame(0x8003, CMD_SYSTEM_BUS, TYPE_REQUEST, &wr)
            );
            s.write_all(&frame(0x8003, CMD_SYSTEM_BUS, TYPE_SUCCESS, &[]))
                .unwrap();
        });
        let stream = TcpStream::connect(addr).unwrap();
        let mut c = Client::handshake(stream, Duration::from_secs(10)).unwrap();
        c.run_for(10_000).unwrap();
        assert_eq!(
            c.take_events(),
            vec![GpioEvent {
                descriptor: 7,
                time_ns: 1234,
                state: true
            }]
        );
        assert_eq!(
            c.sysbus_read_u32s(3, 0x5FFF_0000, 2).unwrap(),
            vec![0xDEAD_BEEF, 42]
        );
        c.sysbus_write_u32(3, 0x2000_1000, 5).unwrap();
        server.join().unwrap();
        // Every message Renode's receive thread received is counted:
        // CHECK_VERSION, RUN_FOR, the event's answer, the read, the write.
        assert_eq!(c.messages_sent(), 5);
    }

    fn hold_frame(mid: u16, callback: i32, ns: u64) -> Vec<u8> {
        let mut d = callback.to_le_bytes().to_vec();
        d.extend_from_slice(&ns.to_le_bytes());
        frame(mid, CMD_TIME_ELAPSED, TYPE_EVENT_REQUEST, &d)
    }

    fn gpio_event(descriptor: i32, time_ns: u64, state: bool) -> Vec<u8> {
        let mut ev = Vec::new();
        ev.extend_from_slice(&descriptor.to_le_bytes());
        ev.extend_from_slice(&time_ns.to_le_bytes());
        ev.push(u8::from(state));
        ev.extend_from_slice(&[0u8; 7]);
        ev
    }

    /// ADR-003 Amendment 13 (HG1): the held drive's wire format against
    /// Renode 1.17.0's `TimeElapsedCallbackCommand` (`HandleRequest` takes a
    /// 4-byte i32 callback id and answers Success; `OnSyncedState` sends an
    /// EventRequest of command 7 carrying the packed i32 id and u64 ns, and
    /// waits for a Success response under the event's id). A GPIO event
    /// before a hold is recorded and answered; a nested request inside a
    /// hold is an ordinary request; the RUN_FOR's answer after the last
    /// hold ends the chunk; a hold payload of the wrong size is refused.
    /// Every message bb sends is counted.
    #[test]
    fn held_drive_wire_format() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            assert_eq!(
                read_frame(&mut s),
                frame(0x8000, CMD_CHECK_VERSION, TYPE_REQUEST, &[0, 0, 0, 0])
            );
            s.write_all(&frame(0x8000, CMD_CHECK_VERSION, TYPE_SUCCESS, &[]))
                .unwrap();
            // The registration: command 7, request, the i32 id.
            assert_eq!(
                read_frame(&mut s),
                frame(
                    0x8001,
                    CMD_TIME_ELAPSED,
                    TYPE_REQUEST,
                    &0x0B0Bi32.to_le_bytes()
                )
            );
            s.write_all(&frame(0x8001, CMD_TIME_ELAPSED, TYPE_SUCCESS, &[]))
                .unwrap();
            // The chunk's RUN_FOR (two cells), not answered yet.
            assert_eq!(
                read_frame(&mut s),
                frame(0x8002, CMD_RUN_FOR, TYPE_REQUEST, &20_000u64.to_le_bytes())
            );
            // A GPIO event, then the hold at 10 us.
            s.write_all(&frame(
                0x0005,
                CMD_GPIO,
                TYPE_EVENT_REQUEST,
                &gpio_event(7, 4_000, true),
            ))
            .unwrap();
            assert_eq!(
                read_frame(&mut s),
                frame(0x0005, CMD_GPIO, TYPE_SUCCESS, &[])
            );
            s.write_all(&hold_frame(0x0006, 0x0B0B, 10_000)).unwrap();
            // A nested request inside the hold.
            assert_eq!(
                read_frame(&mut s),
                frame(0x8003, CMD_GET_TIME, TYPE_REQUEST, &[0u8; 8])
            );
            s.write_all(&frame(
                0x8003,
                CMD_GET_TIME,
                TYPE_SUCCESS,
                &10_000u64.to_le_bytes(),
            ))
            .unwrap();
            // The answer: a Success response of command 7 under the hold's id.
            assert_eq!(
                read_frame(&mut s),
                frame(0x0006, CMD_TIME_ELAPSED, TYPE_SUCCESS, &[])
            );
            s.write_all(&hold_frame(0x0007, 0x0B0B, 20_000)).unwrap();
            assert_eq!(
                read_frame(&mut s),
                frame(0x0007, CMD_TIME_ELAPSED, TYPE_SUCCESS, &[])
            );
            // The RUN_FOR's answer ends the chunk.
            s.write_all(&frame(0x8002, CMD_RUN_FOR, TYPE_SUCCESS, &[]))
                .unwrap();
            // A second chunk: a short hold payload is refused.
            assert_eq!(
                read_frame(&mut s),
                frame(0x8004, CMD_RUN_FOR, TYPE_REQUEST, &10_000u64.to_le_bytes())
            );
            s.write_all(&frame(
                0x0008,
                CMD_TIME_ELAPSED,
                TYPE_EVENT_REQUEST,
                &[0u8; 8],
            ))
            .unwrap();
        });
        let stream = TcpStream::connect(addr).unwrap();
        let mut c = Client::handshake(stream, Duration::from_secs(10)).unwrap();
        c.register_time_elapsed(0x0B0B).unwrap();
        let rf = c.send_run_for(20_000).unwrap();
        assert_eq!(rf, 0x8002);
        assert_eq!(
            c.next_held(rf).unwrap(),
            Held::Hold {
                mid: 0x0006,
                callback: 0x0B0B,
                ns: 10_000
            }
        );
        assert_eq!(
            c.take_events(),
            vec![GpioEvent {
                descriptor: 7,
                time_ns: 4_000,
                state: true
            }]
        );
        assert_eq!(c.get_time().unwrap(), 10_000);
        c.ack_hold(0x0006).unwrap();
        assert_eq!(
            c.next_held(rf).unwrap(),
            Held::Hold {
                mid: 0x0007,
                callback: 0x0B0B,
                ns: 20_000
            }
        );
        c.ack_hold(0x0007).unwrap();
        assert_eq!(c.next_held(rf).unwrap(), Held::RunForDone);
        let rf2 = c.send_run_for(10_000).unwrap();
        let e = c.next_held(rf2).unwrap_err().to_string();
        assert!(e.contains("expected 12 bytes, got 8"), "{e}");
        server.join().unwrap();
        // CHECK_VERSION, registration, RUN_FOR, the event's answer, GET_TIME,
        // two hold answers, the second RUN_FOR.
        assert_eq!(c.messages_sent(), 8);
    }

    /// ADR-003 Amendment 13 (HG1): a RUN_FOR answered with an error, or a
    /// response that is not the in-flight RUN_FOR's, fails `next_held`
    /// instead of being taken for the chunk's end.
    #[test]
    fn held_drive_refuses_foreign_responses() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            read_frame(&mut s);
            s.write_all(&frame(0x8000, CMD_CHECK_VERSION, TYPE_SUCCESS, &[]))
                .unwrap();
            read_frame(&mut s);
            s.write_all(&frame(0x8001, CMD_RUN_FOR, TYPE_ERROR, b"bad\0"))
                .unwrap();
            read_frame(&mut s);
            s.write_all(&frame(0x8002, CMD_GET_TIME, TYPE_SUCCESS, &[0u8; 8]))
                .unwrap();
            read_frame(&mut s);
            s.write_all(&frame(0x8001, CMD_RUN_FOR, TYPE_SUCCESS, &[]))
                .unwrap();
        });
        let stream = TcpStream::connect(addr).unwrap();
        let mut c = Client::handshake(stream, Duration::from_secs(10)).unwrap();
        let rf = c.send_run_for(10_000).unwrap();
        let e = c.next_held(rf).unwrap_err().to_string();
        assert!(e.contains("RUN_FOR answered with type 4: bad"), "{e}");
        // A response of another command under the RUN_FOR's id.
        let rf = c.send_run_for(10_000).unwrap();
        let e = c.next_held(rf).unwrap_err().to_string();
        assert!(e.contains("expected the RUN_FOR"), "{e}");
        // The success of another (earlier) RUN_FOR id.
        let rf = c.send_run_for(10_000).unwrap();
        assert_eq!(rf, 0x8003);
        let e = c.next_held(rf).unwrap_err().to_string();
        assert!(e.contains("response id 0x8001"), "{e}");
        server.join().unwrap();
    }

    /// ADR-003 Amendment 13 (HG1): outside [`Client::next_held`] a hold is
    /// a server request bb does not serve. A hold that arrives while an
    /// ordinary request waits for its answer (a second registration's hold,
    /// or one outside a chunk) is answered `InvalidCommand` and fails the
    /// request (`server_request`), never taken for an event or a response.
    #[test]
    fn hold_outside_a_chunk_is_refused() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            read_frame(&mut s);
            s.write_all(&frame(0x8000, CMD_CHECK_VERSION, TYPE_SUCCESS, &[]))
                .unwrap();
            assert_eq!(
                read_frame(&mut s),
                frame(0x8001, CMD_GET_TIME, TYPE_REQUEST, &[0u8; 8])
            );
            s.write_all(&hold_frame(0x0004, 0x0B0B, 10_000)).unwrap();
            assert_eq!(
                read_frame(&mut s),
                frame(0x0004, CMD_TIME_ELAPSED, TYPE_INVALID_COMMAND, &[])
            );
        });
        let stream = TcpStream::connect(addr).unwrap();
        let mut c = Client::handshake(stream, Duration::from_secs(10)).unwrap();
        let e = c.get_time().unwrap_err().to_string();
        assert!(
            e.contains("unexpected server request: command 7, type 1"),
            "{e}"
        );
        server.join().unwrap();
    }

    /// ADR-003 Amendment 13: the negative controls' wrong answers on the
    /// wire (`Fault::BadHoldAck`): `InvalidCommand` and `Error` under the
    /// hold's id, `Success` under an id with bit 8 flipped and bit 15 clear,
    /// and two `Success` answers. Each is counted.
    #[test]
    fn bad_hold_answers_on_the_wire() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            read_frame(&mut s);
            s.write_all(&frame(0x8000, CMD_CHECK_VERSION, TYPE_SUCCESS, &[]))
                .unwrap();
            assert_eq!(
                read_frame(&mut s),
                frame(0x0006, CMD_TIME_ELAPSED, TYPE_INVALID_COMMAND, &[])
            );
            assert_eq!(
                read_frame(&mut s),
                frame(
                    0x0006,
                    CMD_TIME_ELAPSED,
                    TYPE_ERROR,
                    b"a wrong hold answer (Fault::BadHoldAck)"
                )
            );
            assert_eq!(
                read_frame(&mut s),
                frame(0x0106, CMD_TIME_ELAPSED, TYPE_SUCCESS, &[])
            );
            for _ in 0..2 {
                assert_eq!(
                    read_frame(&mut s),
                    frame(0x0006, CMD_TIME_ELAPSED, TYPE_SUCCESS, &[])
                );
            }
        });
        let stream = TcpStream::connect(addr).unwrap();
        let mut c = Client::handshake(stream, Duration::from_secs(10)).unwrap();
        for kind in [
            BadAck::InvalidCommand,
            BadAck::Error,
            BadAck::WrongId,
            BadAck::Twice,
        ] {
            c.ack_hold_bad(0x0006, kind).unwrap();
        }
        server.join().unwrap();
        assert_eq!(c.messages_sent(), 6);
    }

    /// [`EC_MESSAGE_LIMIT`] holds for the held drive's own messages too: a
    /// chunk's `RUN_FOR` and a hold answer past it are refused unsent.
    #[test]
    fn held_messages_count_against_the_limit() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            read_frame(&mut s);
            s.write_all(&frame(0x8000, CMD_CHECK_VERSION, TYPE_SUCCESS, &[]))
                .unwrap();
        });
        let stream = TcpStream::connect(addr).unwrap();
        let mut c = Client::handshake(stream, Duration::from_secs(10)).unwrap();
        server.join().unwrap();
        c.sent = EC_MESSAGE_LIMIT;
        for e in [
            c.send_run_for(10_000).map(|_| ()).unwrap_err(),
            c.ack_hold(0x0006).unwrap_err(),
            c.ack_hold_bad(0x0006, BadAck::Twice).unwrap_err(),
            c.register_time_elapsed(1).unwrap_err(),
        ] {
            assert!(
                e.to_string().contains("messages sent on one connection"),
                "{e}"
            );
        }
        assert_eq!(c.messages_sent(), EC_MESSAGE_LIMIT);
    }

    /// ADR-015 D5: the reverse connection's wire format, as Renode 1.17.0's
    /// client produces it (checked against a running Renode, ADR-015
    /// Amendment 2): Renode connects and sends `CHECK_VERSION` with id
    /// 0x8001, `bb` answers under that id; `bb`'s requests carry ids with
    /// bit 15 clear from 0; a GPIO event carries bit 15 (0x8002) and is
    /// answered under its id. A reconnected client sends nothing first, so
    /// [`Client::reverse`] checks the version itself. A wrong version is
    /// refused.
    #[test]
    fn reverse_connection_wire_format() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let renode = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).unwrap();
            s.write_all(&frame(
                0x8001,
                CMD_CHECK_VERSION,
                TYPE_REQUEST,
                &[0, 0, 0, 0],
            ))
            .unwrap();
            assert_eq!(
                read_frame(&mut s),
                frame(0x8001, CMD_CHECK_VERSION, TYPE_SUCCESS, &[])
            );
            assert_eq!(
                read_frame(&mut s),
                frame(0x0000, CMD_RUN_FOR, TYPE_REQUEST, &10_000u64.to_le_bytes())
            );
            let mut ev = Vec::new();
            ev.extend_from_slice(&3i32.to_le_bytes());
            ev.extend_from_slice(&5000u64.to_le_bytes());
            ev.push(0);
            ev.extend_from_slice(&[0u8; 7]);
            s.write_all(&frame(0x8002, CMD_GPIO, TYPE_EVENT_REQUEST, &ev))
                .unwrap();
            assert_eq!(
                read_frame(&mut s),
                frame(0x8002, CMD_GPIO, TYPE_SUCCESS, &[])
            );
            s.write_all(&frame(0x0000, CMD_RUN_FOR, TYPE_SUCCESS, &[]))
                .unwrap();
            assert_eq!(
                read_frame(&mut s),
                frame(0x0001, CMD_GET_TIME, TYPE_REQUEST, &0u64.to_le_bytes())
            );
            s.write_all(&frame(
                0x0001,
                CMD_GET_TIME,
                TYPE_SUCCESS,
                &10_000u64.to_le_bytes(),
            ))
            .unwrap();
            drop(s);
            // The reconnect: nothing first, bb checks the version.
            let mut s = TcpStream::connect(addr).unwrap();
            assert_eq!(
                read_frame(&mut s),
                frame(0x0000, CMD_CHECK_VERSION, TYPE_REQUEST, &[0, 0, 0, 0])
            );
            s.write_all(&frame(0x0000, CMD_CHECK_VERSION, TYPE_SUCCESS, &[]))
                .unwrap();
            drop(s);
            // A Renode of another protocol version.
            let mut s = TcpStream::connect(addr).unwrap();
            s.write_all(&frame(
                0x8001,
                CMD_CHECK_VERSION,
                TYPE_REQUEST,
                &[1, 0, 0, 0],
            ))
            .unwrap();
            let r = read_frame(&mut s);
            assert_eq!(&r[..2], &0x8001u16.to_le_bytes());
            assert_eq!(&r[6..9], &[0, 0, TYPE_ERROR]);
        });
        let (s, _) = listener.accept().unwrap();
        let mut c = Client::accept_reverse(s, Duration::from_secs(10)).unwrap();
        c.run_for(10_000).unwrap();
        assert_eq!(
            c.take_events(),
            vec![GpioEvent {
                descriptor: 3,
                time_ns: 5000,
                state: false
            }]
        );
        assert_eq!(c.get_time().unwrap(), 10_000);
        // The answer to CHECK_VERSION, RUN_FOR, the event's answer, GET_TIME.
        assert_eq!(c.messages_sent(), 4);
        let (s, _) = listener.accept().unwrap();
        Client::reverse(s, Duration::from_secs(10)).unwrap();
        let (s, _) = listener.accept().unwrap();
        let e = Client::accept_reverse(s, Duration::from_secs(10))
            .err()
            .unwrap()
            .to_string();
        assert!(e.contains("version"), "{e}");
        renode.join().unwrap();
    }

    /// ADR-017 D4: with a mirror, every GPIO event the client receives
    /// goes to it too, where it arrives (one `seq` step each); an event
    /// received before the mirror existed reaches it only through the
    /// advance's seeding from `buffered_events`; `restore_events` (a
    /// reconnect) does not push.
    #[test]
    fn events_are_mirrored_where_they_arrive() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            read_frame(&mut s);
            s.write_all(&frame(0x8000, CMD_CHECK_VERSION, TYPE_SUCCESS, &[]))
                .unwrap();
            for (id, (d, t)) in [(0x8001u16, (2i32, 100_000u64)), (0x8002, (3, 105_000))] {
                assert_eq!(
                    read_frame(&mut s),
                    frame(id, CMD_RUN_FOR, TYPE_REQUEST, &10_000u64.to_le_bytes())
                );
                let mut ev = Vec::new();
                ev.extend_from_slice(&d.to_le_bytes());
                ev.extend_from_slice(&t.to_le_bytes());
                ev.push(1);
                ev.extend_from_slice(&[0u8; 7]);
                s.write_all(&frame(0x8010, CMD_GPIO, TYPE_EVENT_REQUEST, &ev))
                    .unwrap();
                assert_eq!(
                    read_frame(&mut s),
                    frame(0x8010, CMD_GPIO, TYPE_SUCCESS, &[])
                );
                s.write_all(&frame(id, CMD_RUN_FOR, TYPE_SUCCESS, &[]))
                    .unwrap();
            }
        });
        let ev = |descriptor, time_ns| GpioEvent {
            descriptor,
            time_ns,
            state: true,
        };
        let stream = TcpStream::connect(addr).unwrap();
        let mut c = Client::handshake(stream, Duration::from_secs(10)).unwrap();
        // Received between two grants, before the mirror exists (as a
        // brown-out's reset events arrive while Renode is paused).
        c.run_for(10_000).unwrap();
        let m = std::sync::Arc::new(std::sync::Mutex::new(crate::CpuInspect::default()));
        c.set_mirror(Some(m.clone()));
        assert_eq!(c.buffered_events(), [ev(2, 100_000)]);
        assert!(m.lock().unwrap().events.is_empty());
        // The advance seeds the mirror: carried events, then the buffer.
        let carried = [ev(1, 100_000)];
        m.lock().unwrap().reset(
            (100_000, 110_000),
            [(bbcore::Level::Low, false); 4].into_iter(),
            &carried,
            c.buffered_events(),
        );
        c.run_for(10_000).unwrap();
        {
            let v = m.lock().unwrap();
            assert_eq!(v.events, [ev(1, 100_000), ev(2, 100_000), ev(3, 105_000)]);
            assert_eq!(v.seq, 2);
            assert_eq!(v.grant_ns, Some((100_000, 110_000)));
        }
        assert_eq!(c.take_events(), [ev(2, 100_000), ev(3, 105_000)]);
        c.restore_events(vec![ev(0, 104_000)]);
        assert_eq!(c.buffered_events(), [ev(0, 104_000)]);
        let v = m.lock().unwrap().clone();
        assert_eq!(
            (v.events.len(), v.seq),
            (3, 2),
            "restore_events pushes nothing"
        );
        server.join().unwrap();
    }

    /// The 1.17.1 trial: a client's limit is [`EC_MESSAGE_LIMIT`] by
    /// default; lifted (`None`) a request past it is sent and answered, and
    /// put back it refuses again without sending.
    #[test]
    fn message_limit_can_be_lifted() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            read_frame(&mut s);
            s.write_all(&frame(0x8000, CMD_CHECK_VERSION, TYPE_SUCCESS, &[]))
                .unwrap();
            assert_eq!(
                read_frame(&mut s),
                frame(0x8001, CMD_GET_TIME, TYPE_REQUEST, &[0u8; 8])
            );
            s.write_all(&frame(
                0x8001,
                CMD_GET_TIME,
                TYPE_SUCCESS,
                &42u64.to_le_bytes(),
            ))
            .unwrap();
            let mut b = [0u8; 1];
            assert_eq!(s.read(&mut b).unwrap(), 0, "sent past the restored limit");
        });
        let stream = TcpStream::connect(addr).unwrap();
        let mut c = Client::handshake(stream, Duration::from_secs(10)).unwrap();
        assert_eq!(c.limit, Some(EC_MESSAGE_LIMIT), "the default");
        c.sent = EC_MESSAGE_LIMIT;
        c.set_message_limit(None);
        assert_eq!(c.get_time().unwrap(), 42);
        assert_eq!(c.messages_sent(), EC_MESSAGE_LIMIT + 1);
        c.set_message_limit(Some(EC_MESSAGE_LIMIT));
        let err = c.get_time().unwrap_err().to_string();
        assert!(err.contains("messages sent on one connection"), "{err}");
        c.close();
        server.join().unwrap();
    }

    /// ADR-004 Amendment 8: at [`EC_MESSAGE_LIMIT`] a request fails with a
    /// clear error and sends nothing (Renode 1.17.0 would crash a little
    /// later); events carried over a reconnect keep their order.
    #[test]
    fn message_limit_fails_before_renode_would_crash() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            read_frame(&mut s);
            s.write_all(&frame(0x8000, CMD_CHECK_VERSION, TYPE_SUCCESS, &[]))
                .unwrap();
            // Nothing more may arrive: the next read sees the close.
            let mut b = [0u8; 1];
            assert_eq!(
                s.read(&mut b).unwrap(),
                0,
                "a request was sent past the limit"
            );
        });
        let stream = TcpStream::connect(addr).unwrap();
        let mut c = Client::handshake(stream, Duration::from_secs(10)).unwrap();
        c.sent = EC_MESSAGE_LIMIT;
        let err = c.get_time().unwrap_err().to_string();
        assert!(err.contains("524 000"), "{err}");
        let ev = |d| GpioEvent {
            descriptor: d,
            time_ns: 1,
            state: true,
        };
        c.events = vec![ev(3)];
        c.restore_events(vec![ev(1), ev(2)]);
        assert_eq!(c.take_events(), vec![ev(1), ev(2), ev(3)]);
        c.close();
        server.join().unwrap();
    }
}
