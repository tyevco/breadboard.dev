#!/usr/bin/env python3
"""ADR-003 Amendment 13 (O0b): the checks of `make held-equiv` (HG4, held step 1), `make
held-equiv-test` (HG2) and `make ec-reconnect` (HG3, its held legs; both held step 3).

scripts/held_equiv.sh runs every case of its manifest (<out>/cases.tsv) for one case set (full,
test or ec) and this script checks the runs it left in <out>. One manifest line per run,
tab-separated:

    name  drive  gold  twin  flags  env  args

- drive: `held` (`--renode-drive held`), `run-for` (`--renode-drive run-for`, a twin), `auto`
  (`--renode-drive auto`, which must pick run-for), `auto-held` (`--renode-drive auto`, which must
  pick held: the selection), `default` and `default-held` (no `--renode-drive`: bb run's default,
  `auto` since held step 3b, ADR-003 Amendment 15; checked as `auto` and `auto-held`) or `refuse`
  (`--renode-drive held`, which must be refused);
- gold: a committed hash file (sha256sum format, relative to the repository), or `-`; every line of
  it must hold, the whole events.jsonl included where it has that line;
- twin: the name of a `run-for` run of the same arguments, or `-`; nets.csv, nets.vcd and the whole
  events.jsonl must be byte-identical to it (grant records included: every grant of a one-cell run
  is one cell in both drives);
- flags, comma-separated: `logset` (the run's Renode warning and error lines equal its twin's),
  `uart` (at least one UART log record: the UARTE's PPI path ran), `reconnect` (at least one
  External Control reconnect: the engine's stderr line "External Control reconnected <n> times",
  and on a held run n equal to the summary's reconnects), `autoline` / `noautoline` (`auto`'s
  stderr line "Renode drive run-for (auto: <reason>)" present / absent), `nolog` (run without
  BB_RENODE_LOG_COPY: the log knob's control, which must leave no copy), `jit` (run with an empty
  BB_CACHE_DIR, <out>/<name>.cache, which must then hold exactly one JIT startup profile in
  renode-jit/ and nothing else there: the gather's end of run, ADR-004 Amendments 6 and 9),
  `det=<group>` (a determinism group: every member byte-identical), and `expect=<text>` (a
  refusal's reason contains it);
- env: the environment the run had (`-` for none), e.g. `BB_RENODE_HELD_CHUNK=100`;
- args: the bb run arguments (without --out and --renode-drive).

Every run leaves <out>/<name>/ (its outputs), <name>.log (bb's stdout and stderr), <name>.rc (its
exit status) and, unless `nolog`, <name>.logs/<engine>.renode.log (BB_RENODE_LOG_COPY).

What a run must show, by drive:

- held, auto-held and default-held: exit 0; exactly one held summary line, mode=held, k =
  BB_RENODE_HELD_CHUNK or 1000, holds = t_end / L, chunks = ceil(holds / k), registrations =
  reconnects + 1, one t = 0 hold (stray = 1), no machine reset; a project run's run.json, which
  must exist, with options.renode_drive "held" (a board file writes no run.json: the summary is its
  record); its renode.log copy with no External Control warning or error (`[ERROR] bb:`,
  `[WARNING] bb:`);
- run-for: exit 0; no held summary; run.json (required on a project run) without renode_drive; no
  External Control line;
- auto and default: as run-for (the brown-out boards and a run that is not one-cell must not run
  held);
- refuse: exit status != 0, no --out directory at all (bb makes it, and writes a project's
  deck.cir, before Renode starts), no Renode started (no renode.log copy), the reason.

The log check's own negative controls (`--self-test`, also run by every gate): a copy of a real
held renode.log with each External Control error line that Renode 1.17.0 logs for a wrong hold
answer (the lines HG1's `Fault::BadHoldAck` runs produce: an InvalidCommand answer, an Error answer,
a wrong id) must be flagged; a warning line only the held log has must fail the warning-set
comparison; Renode's `Thread has been woken up` diagnostic must not; a missing log must fail.

    check_held_equiv.py <repo> <out> [<label>]  every check; exit 0 iff all pass (<label>, default
                                                held-equiv, prefixes every line)
    check_held_equiv.py --self-test [<log>]     the log check's negative controls alone
"""
import hashlib
import json
import os
import re
import sys

SUMMARY = re.compile(
    r"(\S+): held drive: mode=(\S+) k=(\d+) holds=(\d+) chunks=(\d+) registrations=(\d+) "
    r"stray=(\d+) reconnects=(\d+) resets=(\d+)"
)
AUTO_LINE = "Renode drive run-for (auto:"
# The drives a run is counted and checked as held by: --renode-drive held, auto that must pick held,
# and no --renode-drive (bb run's default, auto) that must pick held.
HELD_DRIVES = ("held", "auto-held", "default-held")
DRIVES = HELD_DRIVES + ("run-for", "auto", "default", "refuse")
RECONNECTED = re.compile(r"(\S+): External Control reconnected ([0-9]+) times")
# The startup JIT profile a gathering run leaves (ADR-004 Amendment 6; as make jit-profile-stress).
JIT_PROFILE = re.compile(r"renode-[0-9a-f]{16}_[^ /]*\.prof")
# Renode's MonitorCondition diagnostic, which both drives produce (ADR-003 Amendment 13, "What the
# spike measured", Logs): allowed, never compared.
WAKE = re.compile(r"Thread has been woken up [0-9]+ times")
STAMP = re.compile(r"^(\(bb\) )?\[[0-9:.]+\] ")
REPEAT = re.compile(r" \([0-9]+\)$")
WORKDIR = re.compile(r"bb-renode-[0-9]+-[0-9]+")
# The External Control lines Renode 1.17.0 logs for a wrong hold answer (its client is named bb):
# the first line of each, as HG1's Fault::BadHoldAck runs and the spike's negative control
# (docs/research/o0b-results.md, section 5) recorded them. HG1
# (engines/cpu-renode/tests/held.rs, held_bad_hold_answers_show_in_renode_log) reads this table and
# requires each entry to start the first External Control line of its real Fault::BadHoldAck run, so
# keep its form: one `"kind": "line",` per line.
BAD_ANSWER_LINES = {
    "invalid": "[ERROR] bb: Command TimeElapsedCallback is not supported by the connected external",
    "error": "[ERROR] bb: Command TimeElapsedCallback failed with: ",
    "wrong id": "[ERROR] bb: Request stack (<- means received):",
}
UNITS = {"fs": 1, "ps": 10**3, "ns": 10**6, "us": 10**9, "ms": 10**12, "s": 10**15}


def fs_of(text):
    m = re.fullmatch(r"([0-9]+)(fs|ps|ns|us|ms|s)", text)
    if not m:
        raise ValueError(f"not a time: {text!r}")
    return int(m.group(1)) * UNITS[m.group(2)]


def option(args, name, default=None):
    """The last value of `name` in an argument list."""
    val = default
    for i, a in enumerate(args):
        if a == name and i + 1 < len(args):
            val = args[i + 1]
    return val


def sha256(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def non_grant(run):
    """Write <run>/non-grant-records (the golden files hash it) and return its path."""
    out = os.path.join(run, "non-grant-records")
    with open(os.path.join(run, "events.jsonl"), "rb") as f, open(out, "wb") as g:
        for line in f:
            if b'"type":"grant"' not in line:
                g.write(line)
    return out


def renode_logs(out, name):
    d = os.path.join(out, name + ".logs")
    if not os.path.isdir(d):
        return []
    return sorted(os.path.join(d, f) for f in os.listdir(d) if f.endswith(".renode.log"))


def ec_lines(text):
    """The External Control warning and error lines of a renode.log."""
    return [l for l in text.splitlines() if "[ERROR] bb:" in l or "[WARNING] bb:" in l]


def warning_set(text):
    """The warning and error lines, timestamps, the collapsed-repeat suffix and the engine's work
    directory normalised, without Renode's wake diagnostic, as a sorted set."""
    out = set()
    for line in text.splitlines():
        line = STAMP.sub("", line)
        if not (line.startswith("[WARNING]") or line.startswith("[ERROR]")):
            continue
        if WAKE.search(line):
            continue
        out.add(WORKDIR.sub("bb-renode-PID-N", REPEAT.sub("", line)))
    return sorted(out)


def log_problems(log, twin_log=None):
    """Why a held run's renode.log fails the check (empty: it passes)."""
    if log is None or not os.path.isfile(log) or os.path.getsize(log) == 0:
        return [f"no renode.log copy ({log})"]
    text = open(log, errors="replace").read()
    probs = [f"External Control line: {l.strip()}" for l in ec_lines(text)]
    if twin_log is not None:
        if not os.path.isfile(twin_log) or os.path.getsize(twin_log) == 0:
            probs.append(f"the run-for twin has no renode.log copy ({twin_log})")
        else:
            a, b = warning_set(text), warning_set(open(twin_log, errors="replace").read())
            probs += [f"warning only in the held log: {l}" for l in sorted(set(a) - set(b))]
            probs += [f"warning only in the run-for log: {l}" for l in sorted(set(b) - set(a))]
    return probs


def self_test(base_log=None):
    """The log check's negative controls; returns (passed, messages)."""
    msgs, ok = [], True
    if base_log and os.path.isfile(base_log):
        base = open(base_log, errors="replace").read()
        src = base_log
    else:
        base = "[12:00:00.0000] [INFO] System bus created.\n"
        src = "a synthetic log"
    if not base.endswith("\n"):
        base += "\n"  # a killed Renode may leave its last line unterminated
    tmp = os.path.join(os.environ.get("TMPDIR", "/tmp"), f"held-equiv-selftest-{os.getpid()}")
    os.makedirs(tmp, exist_ok=True)
    clean = os.path.join(tmp, "clean.renode.log")
    with open(clean, "w") as f:
        f.write(base)

    def write(name, text):
        p = os.path.join(tmp, name)
        with open(p, "w") as f:
            f.write(text)
        return p

    if log_problems(clean, clean):
        ok = False
        msgs.append(f"the clean log ({src}) is flagged against itself: {log_problems(clean, clean)}")
    for kind, line in BAD_ANSWER_LINES.items():
        bad = write(f"bad-{kind.replace(' ', '-')}.renode.log", base + f"[12:00:01.0000] {line}\n")
        probs = log_problems(bad, clean)
        if not any("External Control line" in p for p in probs):
            ok = False
            msgs.append(f"a {kind} hold answer's line was not flagged")
        if not any("warning only in the held log" in p for p in probs):
            ok = False
            msgs.append(f"a {kind} hold answer's line was not in the warning-set difference")
    extra = write("extra.renode.log", base + "(bb) [12:00:01.0000] [WARNING] sysbus: a warning only here.\n")
    if not any("warning only in the held log" in p for p in log_problems(extra, clean)):
        ok = False
        msgs.append("a warning only in the held log was not flagged")
    wake = write(
        "wake.renode.log",
        base + "[12:00:01.0000] [WARNING] Thread has been woken up 2 times, verify your condition (3)\n",
    )
    if log_problems(wake, clean):
        ok = False
        msgs.append(f"Renode's wake diagnostic was flagged: {log_problems(wake, clean)}")
    if not log_problems(os.path.join(tmp, "missing.renode.log")):
        ok = False
        msgs.append("a missing log was not flagged")
    for f in os.listdir(tmp):
        os.remove(os.path.join(tmp, f))
    os.rmdir(tmp)
    if ok:
        msgs.append(
            f"the log check flags each wrong hold answer's line ({', '.join(BAD_ANSWER_LINES)}), a "
            f"warning only the held log has and a missing log, and allows the wake diagnostic (on {src})"
        )
    return ok, msgs


def read_manifest(path):
    cases = []
    with open(path) as f:
        for line in f:
            line = line.rstrip("\n")
            if not line:
                continue
            name, drive, gold, twin, flags, env, args = line.split("\t", 6)
            if drive not in DRIVES:
                raise ValueError(f"{path}: {name}: unknown drive {drive!r}")
            fl = {}
            for x in flags.split(","):
                if x and x != "-":
                    k, _, v = x.partition("=")
                    fl[k] = v or True
            envs = dict(e.split("=", 1) for e in env.split()) if env != "-" else {}
            cases.append(
                dict(name=name, drive=drive, gold=None if gold == "-" else gold,
                     twin=None if twin == "-" else twin, flags=fl, env=envs, args=args.split())
            )
    return cases


def check(repo, out, label="held-equiv"):
    cases = read_manifest(os.path.join(out, "cases.tsv"))
    fails, report = [], []

    def fail(case, msg):
        fails.append(f"{case}: {msg}")

    for c in cases:
        n, drive, run = c["name"], c["drive"], os.path.join(out, c["name"])
        log_path = os.path.join(out, n + ".log")
        log = open(log_path, errors="replace").read() if os.path.isfile(log_path) else ""
        rc_path = os.path.join(out, n + ".rc")
        rc = int(open(rc_path).read().strip()) if os.path.isfile(rc_path) else None
        sums = [m.groups() for m in SUMMARY.finditer(log)]
        rlogs = renode_logs(out, n)
        wall = re.search(r"wall time ([0-9.]+) s total", log)
        line = f"{n:28} {drive:12} {wall.group(1) + ' s' if wall else '':>10}"

        if drive == "refuse":
            if rc in (None, 0):
                fail(n, f"--renode-drive held was not refused (exit {rc})")
            # Before any output: bb makes the --out directory (and writes a project's deck.cir)
            # before Renode starts, so a refusal that came later, from the engine's own start
            # refusal, would leave the directory. Its absence is the check (as in
            # cli/tests/renode_drive.rs).
            if os.path.exists(run):
                left = sorted(os.listdir(run)) if os.path.isdir(run) else []
                fail(n, f"refused, but after making {run}"
                        + (f" ({', '.join(left)})" if left else "") + " (not before any output)")
            if rlogs:
                fail(n, "refused, but after starting Renode (a renode.log copy exists)")
            want = c["flags"].get("expect")
            if want and want not in log:
                fail(n, f"the refusal does not give the reason ({want!r} not in {n}.log)")
            if sums:
                fail(n, "a held summary on a refused run")
            report.append(line + "  refused" + (f" ({want})" if want else ""))
            continue

        if rc != 0:
            fail(n, f"bb run failed (exit {rc}); {n}.log ends: " + " | ".join(log.strip().splitlines()[-3:]))
            report.append(line + "  FAILED")
            continue
        if not os.path.isfile(os.path.join(run, "events.jsonl")):
            fail(n, "no events.jsonl")
            continue
        non_grant(run)
        # A project run always writes run.json; a board file writes none (its drive is recorded
        # only in the held summary on stderr, which the held branch requires).
        is_project = "--project" in c["args"]
        rj = None
        if os.path.isfile(os.path.join(run, "run.json")):
            rj = json.load(open(os.path.join(run, "run.json")))
        elif is_project:
            fail(n, "no run.json (a project run writes one)")
        rd = (rj or {}).get("options", {}).get("renode_drive")

        if drive in HELD_DRIVES:
            if len(sums) != 1:
                fail(n, f"{len(sums)} held summary lines, expected 1 (a run counted as held prints one)")
            else:
                _, mode, k, holds, chunks, regs, stray, recs, resets = sums[0]
                k, holds, chunks, regs, stray, recs, resets = map(
                    int, (k, holds, chunks, regs, stray, recs, resets))
                want_k = int(c["env"].get("BB_RENODE_HELD_CHUNK", "1000"))
                lattice = fs_of(option(c["args"], "--renode-quantum", "10us"))
                t_end = fs_of(option(c["args"], "--for"))
                cells = t_end // lattice
                if mode != "held":
                    fail(n, f"mode={mode}")
                if k != want_k:
                    fail(n, f"k={k}, expected {want_k}")
                if holds != cells or t_end % lattice:
                    fail(n, f"holds={holds}, expected t_end / L = {cells}")
                if chunks != -(-cells // want_k):
                    fail(n, f"chunks={chunks}, expected ceil({cells} / {want_k})")
                if regs != recs + 1:
                    fail(n, f"registrations={regs}, expected reconnects + 1 = {recs + 1}")
                if stray != 1:
                    fail(n, f"stray={stray}, expected one t = 0 hold")
                if resets:
                    fail(n, f"resets={resets}: a machine reset bb did not make")
                if c["flags"].get("reconnect"):
                    told = [int(m.group(2)) for m in RECONNECTED.finditer(log)]
                    if recs < 1:
                        fail(n, "no External Control reconnect (BB_RENODE_EC_MESSAGES)")
                    elif told != [recs]:
                        fail(n, f"reconnects={recs}, but the engine's reconnect lines say {told}")
                line += f"  k={k} holds={holds} chunks={chunks} reg={regs} rec={recs}"
            if is_project and rd != "held":
                fail(n, f"run.json options.renode_drive is {rd!r}, expected 'held'")
        else:
            if sums:
                fail(n, f"a held summary on a {drive} run")
            if rd is not None:
                fail(n, f"run.json options.renode_drive {rd!r} on a {drive} run (only held runs name it)")
            line += "  run-for"
            if c["flags"].get("reconnect"):
                told = [int(m.group(2)) for m in RECONNECTED.finditer(log)]
                if len(told) != 1 or told[0] < 1:
                    fail(n, f"no External Control reconnect line (BB_RENODE_EC_MESSAGES): {told}")
                else:
                    line += f" rec={told[0]}"
        if c["flags"].get("autoline") and AUTO_LINE not in log:
            fail(n, f"auto did not say why it picked run-for ({AUTO_LINE!r})")
        if c["flags"].get("noautoline") and AUTO_LINE in log:
            fail(n, f"auto printed {AUTO_LINE!r} on a run that is not one-cell")

        if c["gold"]:
            gold = os.path.join(repo, c["gold"])
            bad = []
            for gl in open(gold):
                if not gl.strip():
                    continue
                h, f = gl.split()
                p = os.path.join(run, f)
                if not os.path.isfile(p) or sha256(p) != h:
                    bad.append(f)
            if bad:
                fail(n, f"differs from {c['gold']}: {', '.join(bad)}")
            else:
                line += f"  = {c['gold']} (every line)"
        if c["twin"]:
            t = os.path.join(out, c["twin"])
            bad = [f for f in ("nets.csv", "nets.vcd", "events.jsonl")
                   if not os.path.isfile(os.path.join(t, f))
                   or open(os.path.join(run, f), "rb").read() != open(os.path.join(t, f), "rb").read()]
            if bad:
                fail(n, f"differs from its run-for twin {c['twin']}: {', '.join(bad)}")
            else:
                line += f"  = {c['twin']} (whole files)"
        if c["flags"].get("uart"):
            u = sum(1 for l in open(os.path.join(run, "events.jsonl"))
                    if '"type":"log"' in l and '"msg":"uart' in l)
            if u < 1:
                fail(n, "no UART log record (the UARTE's PPI path did not run)")
            line += f"  uart={u}"

        if c["flags"].get("jit"):
            # A gathering run (an empty BB_CACHE_DIR): Renode stopped with SIGTERM once its External
            # Control client was gone, so the runtime wrote the profile (ADR-004 Amendment 9); a held
            # run's end must reach that path too (a chunk in flight would kill Renode instead).
            jd = os.path.join(out, n + ".cache", "renode-jit")
            left = sorted(os.listdir(jd)) if os.path.isdir(jd) else []
            if len(left) != 1 or not JIT_PROFILE.fullmatch(left[0]):
                fail(n, f"{jd} holds {left}, expected exactly one JIT startup profile")
            else:
                line += "  one JIT profile"

        if c["flags"].get("nolog"):
            # The knob's control: without BB_RENODE_LOG_COPY a held run leaves no copy, so every
            # copy the gate checks was asked for. (That the log check fails a missing copy is the
            # self-test's control.)
            if rlogs or os.path.exists(os.path.join(out, n + ".logs")):
                fail(n, "a renode.log copy without BB_RENODE_LOG_COPY")
            else:
                line += "  no renode.log copy without BB_RENODE_LOG_COPY"
        else:
            if len(rlogs) != 1:
                fail(n, f"{len(rlogs)} renode.log copies in {n}.logs, expected 1")
            else:
                twin_log = None
                if c["flags"].get("logset"):
                    tl = renode_logs(out, c["twin"]) if c["twin"] else []
                    twin_log = tl[0] if len(tl) == 1 else os.path.join(out, f"{c['twin']}.logs", "missing")
                probs = log_problems(rlogs[0], twin_log)
                for p in probs:
                    fail(n, f"renode.log: {p}")
                if not probs:
                    line += "  log ok" + (" (warning set = twin's)" if twin_log else "")
        report.append(line)

    # Determinism groups: every member byte-identical.
    groups = {}
    for c in cases:
        if "det" in c["flags"]:
            groups.setdefault(c["flags"]["det"], []).append(c["name"])
    for g, names in sorted(groups.items()):
        for f in ("nets.csv", "nets.vcd", "events.jsonl"):
            hs = {sha256(os.path.join(out, x, f)) for x in names if os.path.isfile(os.path.join(out, x, f))}
            if len(hs) != 1:
                fail(f"determinism {g}", f"{len(hs)} distinct {f} in {len(names)} runs")
        report.append(f"determinism {g}: {len(names)} runs, one hash per file")

    ok_self, msgs = self_test(next((renode_logs(out, c["name"])[0] for c in cases
                                    if c["drive"] in HELD_DRIVES
                                    and len(renode_logs(out, c["name"])) == 1), None))
    for m in msgs:
        (report if ok_self else fails).append(("log check negative controls: " if ok_self else "") + m)

    for r in report:
        print(f"{label}: {r}")
    held = sum(1 for c in cases if c["drive"] in HELD_DRIVES)
    if fails:
        for f in fails:
            print(f"{label}: FAIL: {f}")
        print(f"{label}: FAIL ({len(fails)} findings; {held} held runs, {len(cases)} runs in all)")
        return 1
    print(f"{label}: PASS ({held} held runs, {len(cases)} runs in all)")
    return 0


def main():
    if len(sys.argv) >= 2 and sys.argv[1] == "--self-test":
        ok, msgs = self_test(sys.argv[2] if len(sys.argv) > 2 else None)
        for m in msgs:
            print(f"held-equiv: self-test: {m}")
        print("held-equiv: self-test " + ("PASS" if ok else "FAIL"))
        return 0 if ok else 1
    if len(sys.argv) not in (3, 4):
        print(__doc__, file=sys.stderr)
        return 2
    return check(*sys.argv[1:])


if __name__ == "__main__":
    sys.exit(main())
