# Breadboard: Renode's GDB stub for bb's GDB proxy only (ADR-008 D10,
# Amendment 8). Run by the session script, in the monitor's Python engine:
#
#     python "exec(open('<this file>').read()); bb_gdb_stub(monitor.Machine, '<proxy>', '<log>', <wait ms>)"
#
# Renode 1.17.0's `machine StartGdbServer <port>` binds the stub on every
# interface (`SocketServerProvider.Start`: `IPAddress.Any`, backlog 1) and
# hands it to whichever client the listener accepts first. So the stub is
# not created up front. A `SocketServerProvider` of our own listens on the
# internal port, with this accept hook attached before it starts listening,
# so every accepted connection passes through it. It binds port 0, so the
# OS picks the port when the listener binds and no other process can take
# it between a choice and the bind (ADR-008 Amendment 13: a port bb chose
# could be taken by another process before Renode bound it, the inferred
# cause of two CI failures with four runs in parallel; `Start` then failed,
# the session script stopped at this line before it connected External
# Control, and bb waited for a connection that never came). The `ready`
# line tells bb which port it got. A failure here (the listener, or the
# script itself) is an `error` line and the call returns normally, so bb
# reads it and fails the run at once. The hook creates the stub
# (`machine.StartGdbServer(terminal, None)`, the variant for a terminal
# that already has its client) only for the connection whose remote end is
# the endpoint bb's proxy wrote to `<proxy>` after its connect returned
# (bb's private workdir). Any other connection is logged and shut down
# without ever reaching a stub. Each decision is one line of `<log>`:
#
#     ready <port>          listening on <port>
#     stub <addr>:<port>    the stub was created for this connection
#     refused <addr>:<port> shut down without a stub
#     error <text>          the script failed (`error script: ...`), the
#                           listener did not start (`error listener: ...`),
#                           or the hook failed (the connection is shut down)
#
# bb starts the run only after it has read `stub <its own endpoint>`.


def bb_gdb_stub(machine, proxy_file, log_file, wait_ms):
    def log(line):
        # Never raise on the listener thread (an exception there ends
        # Renode); bb fails the run when its `stub` line does not come.
        try:
            f = open(log_file, "a")
            f.write(line + "\n")
            f.close()
        except Exception:
            pass

    # The script's own failures (an import, the provider, the hook) become
    # an `error` line too, and the call returns normally, so the session
    # script goes on to connect External Control and bb reads the line at
    # once; uncaught, the monitor would stop the session script here and bb
    # would wait out its startup timeout (ADR-008 Amendment 13).
    try:
        return _bb_gdb_listener(machine, proxy_file, wait_ms, log)
    except Exception as e:
        log("error script: %s" % str(e).replace("\n", " "))
        return None


def _bb_gdb_listener(machine, proxy_file, wait_ms, log):
    import clr
    clr.AddReference("System.Net.Primitives")
    clr.AddReference("System.Net.Sockets")
    from System import Action
    from System.Diagnostics import Stopwatch
    from System.IO import File, Stream
    from System.Net import IPAddress
    from System.Net.Sockets import SocketShutdown
    from System.Threading import Thread
    from Antmicro.Renode.Utilities import SocketServerProvider

    terminal = SocketServerProvider(False, False, "GDB")
    state = {"stub": False}

    def proxy_endpoint():
        watch = Stopwatch.StartNew()
        while not File.Exists(proxy_file):
            if watch.ElapsedMilliseconds >= wait_ms:
                return None
            Thread.Sleep(1)
        return File.ReadAllText(proxy_file).strip()

    def shut(stream):
        try:
            stream.Socket.Shutdown(SocketShutdown.Both)
        except Exception:
            pass

    def accepted(stream):
        # On the listener thread, before the connection's reader starts:
        # nothing the client sent has been read yet.
        try:
            ep = stream.Socket.RemoteEndPoint
            peer = "%s:%d" % (ep.Address, ep.Port)
            if (not state["stub"] and IPAddress.IsLoopback(ep.Address)
                    and proxy_endpoint() == peer):
                machine.StartGdbServer(terminal, None)
                state["stub"] = True
                log("stub " + peer)
            else:
                log("refused " + peer)
                shut(stream)
        except Exception as e:
            log("error %s" % str(e).replace("\n", " "))
            shut(stream)

    terminal.ConnectionAccepted += Action[Stream](accepted)
    try:
        terminal.Start(0)
        log("ready %d" % terminal.Port)
    except Exception as e:
        # bb fails the run at once on this line, not at its startup timeout.
        log("error listener: %s" % str(e).replace("\n", " "))
    return terminal
