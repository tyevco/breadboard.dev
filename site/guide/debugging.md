# Debugging firmware with GDB

`bb run --gdb <port>` lets you debug the simulated MCU's firmware with GDB
while the circuit runs around it (Phase 1 M9, ADR-008 D10 and Amendment 7).
It works on every board with one MCU: the STM32 examples and the nRF52840
of dial-me-spinner.

## Start a debug run

Run `bb run` with `--gdb` and a port, then attach GDB to that port with the
same ELF:

```sh
cd examples/dial-me-spinner
bb run --gdb 3333 --for 120ms --bench bench/cold.toml --out out/debug
```

```sh
gdb-multiarch firmware/prebuilt/led_rail.elf -ex 'target remote :3333'
```

`bb` listens on `127.0.0.1` only. `--gdb 0` picks a free port and prints
it. By default the CPU **waits at reset** until a debugger attaches and
continues, like QEMU's `-S`, so you can set breakpoints before the first
instruction. With `--gdb-wait off` the run starts at once, and you can
attach whenever you like: the CPU halts at its next slice boundary.

`make setup` installs `gdb-multiarch`. Any ARM-capable GDB works, for
example the Zephyr SDK's `arm-zephyr-eabi-gdb`.

To debug from VS Code with cortex-debug, copy the templates in
`docs/templates/vscode/` into your project's `.vscode/`. See
[Viewers and VS Code](./viewing#debugging-from-vs-code).

## What a halt means for the circuit

Virtual time stops while the CPU is halted. The MCU is in the middle of a
time grant: `bb` has asked Renode to run to some time `g`, and Renode has
stopped part-way. ngspice waits at or before `g`. No grant runs past it,
however long you look. When you continue, the run picks up exactly where
it stopped.

## What changes the results, and what does not

These **change nothing**. The run is byte-identical to the run without
GDB, and the gate checks this on the spike and on E1:

- attaching, at reset or in the middle of a run;
- halting with Ctrl-C;
- reading registers and RAM;
- detaching.

These **can change the results**:

- a breakpoint or watchpoint stop, and inserting one;
- a single-step;
- a register or memory write;
- a read of a peripheral or system register, since some registers clear
  bits when read.

A breakpoint ends Renode's time slice at the instruction where it hit.
Renode stamps every pin change in a slice with the slice's start, so the
pin changes in that slice now carry the halt instant instead. On the spike,
two edges move by 40 and 50 ns. On E1, one rise moves by 7.6 µs and VLED
changes by up to 12 mV. A breakpoint early in `main` shifted every later
edge of the spike by up to 150 ns. How long you stay halted does not
matter: the change comes from where the CPU stopped, not when.

So a debug run is a **debug run**. The first operation that can change the
results marks it:

- `events.jsonl` gets one `warn` record from the MCU's engine: `debug run:
  GDB: <what> in (p ns, g ns]: ...`.
- A project's `run.json` has `"debug": true` for every `--gdb` run.
- The summary line says what the debugger did.

Never compare a marked run against a reference. A session that only
attached, read and detached carries no mark, because its outputs are those
of a run without GDB.

A scripted session (GDB in batch mode, the same commands) does give the
same outputs every time: the gate repeats one 21 times on the spike and 5
times on E1.

## What `--gdb` changes about the run

- **Lookahead is off.** A board with a feedback loop runs in one-cell
  grants (`--gdb --lookahead on` is refused). The lookahead promises
  assume the CPU sleeps only in WFI, and a debugger-halted CPU breaks that.
  Lookahead never changes results anyway, only how fast the run goes.
- **Renode starts fresh.** A Renode pool is never used.
- **Renode runs the `run-for` drive.** The held drive has no pause between
  cells, which the GDB proxy needs (ADR-003 Amendment 13).
- **No timeouts.** A halted CPU can hold a grant open for as long as you
  like.

## Inspect the board at a breakpoint

`bb run --gdb <port> --inspect <port>` serves, while the run lasts, a
read-only view of the whole board in your browser (ADR-017). It is meant
to be read while GDB holds the CPU at a breakpoint: the project's KiCad
sheets, with every part pin labelled by its net's voltage (or digital
level), coloured against what the run's assertions expect there; the
board's layout, its pads and copper coloured the same way or by voltage;
and the halt: its reason, the CPU's virtual time, the program counter and
its symbol.

```sh
cd examples/dial-me-spinner
bb run --gdb 3333 --inspect 0 --for 120ms --bench bench/cold.toml \
    --assert asserts/e1.toml --out out/debug
```

`bb` prints the inspector's address on stderr, right after GDB's line:

```text
bb run: inspector: http://127.0.0.1:41235/5f0c...e9/ (read-only; ADR-017)
bb run: inspector: 58 node vectors saved, at least 5 MB over the run (ADR-017 D5)
```

Open that address in a browser on the same machine. `--inspect 0` picks a
free port. The path carries a token that `bb` draws for every run; the
inspector answers nothing without it, and it listens on `127.0.0.1` only.
It needs a project (a board file has no schematic) and `--gdb`, so it runs
on Renode's `run-for` drive, as every `--gdb` run does: `--renode-drive
held` is refused there, and `auto`, the default (ADR-003 Amendment 15),
picks `run-for`; on a one-cell run (a feedback board such as E1, which
`--gdb` makes one-cell) it says so on stderr, before GDB's line (ADR-003
Amendment 13).

### What the page shows

- **The header.** The CPU line, for example `CPU main:U10 halted at
  35.229 ms: breakpoint (sw), PC 0x000037b4 regulator_disable+0x4` (E1
  with `break regulator_disable`), and the circuit line, `Circuit at 35.22
  ms, the last exchange of every engine, 9 µs before the CPU`. A banner
  says when the run carries a debug mark.
- **The sheets.** Each sheet of each board, drawn from the project's own
  `.kicad_sch` files, with pan and zoom (drag, the mouse wheel, and Fit).
  Every pin has a label of at most six characters: a voltage (`3.30V`,
  `321mV`), a level on a digital-only net (`H`, `L`), `Hi-Z` for an MCU
  output whose output enable is off, or `H>L` for a pin the CPU has
  changed since the circuit's last exchange. A pin without a value (off
  the analog scope, unconnected) has an empty label; hover over it for the
  reason. Hovering over a pin shows its net, the exact value in volts, the
  MCU's level, the pending changes and every expectation on the net,
  digital ones included (an edge on `U10.P1.04` is listed on the pins of
  `LED_PWR_EN`). A sheet box in a drawing opens the sheet it names when
  exactly one sheet of the board carries that KiCad page number; when the
  number is missing or repeated, the page says so, and the sheet is chosen
  in the side panel.
- **The layout.** Each board's PCB, drawn from the project's own
  `.kicad_pcb`, under the tab "layout" after its sheets (see below).
- **The side panel.** The boards and their sheets, the CPU's pending pin
  changes, the expectations (those that apply now first, with their
  values against their limits and their windows), and a search over the
  board's nets: type part of a net's name to see its value, the sheets
  its pins are on and a "layout" link that shows the net's copper.

A sheet whose drawing does not match `board.bbm` (a stale schematic, or a
part missing from it) is shown as a table of parts and pins instead, with
the same labels, and the reasons. So is a board with no `.kicad_sch` next
to its netlist or KiCad project.

### The layout

The layout is the `x.kicad_pcb` next to the board's `x.net` or
`x.kicad_pro`, found as the schematic is; `bb.toml` names nothing more.
`bb` reads it before the run starts (KiCad 9 and 10; KiCad 6 to 8 with a
warning) and draws two views: the board from the front, and from the back,
mirrored as you would see it turned over, with its text still reading left
to right. A board without a layout has no layout tab. A layout that does
not read, or that does not match `board.bbm` (a pad on another net than
its pin's, a part pin with no pad, a reference on two footprints), is not
drawn: its tab lists the reasons, without the layout's tools. (KiCad
names the second pad of a no-connect pin `<net>_1`; such a pad counts as
its pin's net.) A footprint that is no part (a mounting
hole, a fiducial) is drawn. The page names the file as `bb.toml` writes
it when it lies inside the project, else by its file name alone: never
by an absolute path.

- **The pads.** Each pad of a part pin carries exactly that pin's label
  from its sheet: the same text, mark and tooltip lines. The labels show
  when the window shows at most 20 mm of the board across (zoom in), or
  at any zoom with the **values** switch, on the nearest copper layer
  shown (the front's pads from the front, the back's from the back). A
  label is made smaller where it would be wider than its pad, so the
  labels of neighbouring pads never run together, and while the labels
  show, the part outlines and the references fade.
- **Status** (the default). A net's pads and copper (tracks, vias, zones
  and other copper shapes) take the sheets' colours: green with a check
  mark when every expectation on the net holds, red with a cross when one
  does not. Copper where no expectation applies keeps a neutral copper
  tone: a warm tan on the front, a cool grey-blue on the back, a stone
  grey on an inner layer, never green or red; the legend shows the three
  tones.
- **Voltage.** One blue ramp of 13 steps, light at 0 V and dark at the
  scale's top, which is the highest voltage on the board at this snapshot
  rounded up to 0.5 V; the legend shows it. Ground is 0 V, and a negative
  value takes the lightest step (the side panel says so). A net that is
  only digital (no analog node) shows its level as a hatch, light for 0
  and dark for 1. Copper without a value is grey. The labels keep the
  normal ink in both modes.
- **Selecting.** Hover over a pad, a track, a via (its hole included), a
  zone or another copper shape: its net's copper stays and the rest
  fades, and the side panel lists the tooltip's
  lines (the net, the exact value, the MCU's level, the expectations; a
  pad of a part pin, its pin's). A click keeps the selection; a click on
  the bare board clears it.
- **Layers.** A switch for each copper layer of the board's stack, the Fab
  layers (part outlines) and the references. Inner layers start hidden. A
  via or a through-hole pad belongs to every copper layer it passes
  through: it stays while any of them is shown, in the tone of the
  nearest one shown, with its label on that layer. Switch the front
  copper off and the back's tracks still end at their vias and pads, with
  the through-hole pads' labels. A via is drawn with the layer of its
  span nearest you, under that layer's pads: a pad and its label stand
  over a via in it, and a via that does not reach the front (a blind
  one) stays under the front's copper.

The layout's SVGs are drawn once, from the file and `board.bbm`'s parts
only, so they do not change while the run lasts; the page colours them
from the same snapshot as the sheets.

### Circuit time and halt time

Every value on the page is the circuit's value at the **last exchange** of
all engines, `t_a`. The CPU halted later, at `t_h`, inside the grant it
was running. The page never shows a value as if it were the value at
`t_h`: no engine computed one there.

Under `--gdb` a board with a feedback loop runs in one-cell grants, so the
two are at most one lattice cell (10 µs) apart. On a board without a loop
the gap can reach `--max-quantum` (10 ms by default); pass `--max-quantum
10us` to keep it at one cell. `--inspect` cannot do that for you: it
would change the grant records, and the inspector changes nothing.

The CPU's GPIO writes between `t_a` and `t_h` have not reached the circuit
yet. The page lists them as **pending** (`P0.06 to 0 at 35.221375 ms`),
at the time the run's `pin_edge` record will later carry, and labels the
pin `H>L`. Pins that a PWM channel drives are not in that list.

A step that executes `wfi` leaves the CPU asleep. GDB shows it stopped,
but virtual time flows until an interrupt wakes it, so the board keeps
running. The page says so, and settles again when the CPU parks at its
wake.

### Colours

The colours come from the run's own assertions (the bench's `[[assert]]`
and the `--assert` files), read from the kernel's evaluator at `t_a`, so
they never disagree with the `assert` records:

- **green with a check mark**: every expectation that applies to the net
  holds now;
- **red with a cross**: one does not;
- **grey**: none applies (no assertion on the net, its window is closed
  or not yet open, its `while` level does not hold, or it is an `at` or a
  record kind, which bound a value only at instants);
- **`!`** after the mark: the net is in range now, but its assertion has
  already failed in this run;
- **`~`**: a `settle` assertion on the net is before its deadline.

A `range` colours the pins of its `net`, not of its `ref`. A package
limit (`limit:<board>:<ref>.<pin>:<key>`, at `pi` or with `--limits`)
colours its one pin. A pin that a bench open fault moved off its net shows
its own node's value and no colour of the net.

E1's own `asserts/e1.toml` colours few nets (LSW-3 colours LED_DIN, LSW-2
colours VLED after a fall). To colour more of the board, pass a second
`--assert` file of `range` assertions over the whole run, for example the
rails, each limit taken from a datasheet and never from a run's values
(`asserts/e1-rails.toml` is such a file for E1: `--assert asserts/e1.toml
--assert asserts/e1-rails.toml`):

```toml
schema = "bb-bench/1"

[[assert]]
name = "3V3-VDD"
kind = "range"
net = "+3V3"
min = "1.7V"
max = "3.366V"
msg = "+3V3 within the nRF52840's VDD range"
```

### Memory

The inspector reads every node of the analog scope at every exchange,
through the same route the assertions use, and in no output file.
ngspice keeps those vectors for the whole run, so `bb` prints an estimate
(at least one point per lattice cell, 8 bytes a point) and refuses a run
whose estimate exceeds 2048 MB. E1 cold's 58 nodes over 120 ms take about
6 MB; a 2.7 s run with 100 nodes about 216 MB.

### What it does not change, and what it cannot do

A run with `--inspect` and no debugger stop gives `nets.csv`, `nets.vcd`,
`events.jsonl` and `run.json` byte-identical to the same run without it.
A session with breakpoints gives the same files with and without it.
`--inspect` is not recorded in `run.json`, and the inspector writes
nothing to `--out` or into the project. When the run ends, the summary
says how many requests it answered, and the server stops.

Its gates: `make inspect-api` (in the nightly tier) checks this
passivity, two breakpoint stops on E1 over HTTP (the layout's pads with
their nets' values among them) and the listener's rules;
`make inspect-test` (local: it needs Playwright with Chromium, which
`make setup` does not install) loads this page in headless Chromium at
each stop, the layout from both sides in both modes included, with
screenshots, a deliberately violated assertion
(`tests/inspect/e1-red.toml`), the wrong-order firmware's negative
control, an attach halt and repeats.

It cannot:

- control the run: continue and step stay with GDB;
- show values between exchanges, values interpolated to the halt, or
  history (read `nets.vcd` in a viewer after the run, see
  [Viewers](./viewing));
- show peripheral registers (reading them can change the results);
- draw silkscreen, board text or custom pad shapes on the layout (it lists
  what it leaves out among the layout's warnings);
- colour wires, or highlight a net across sheets (the layout highlights a
  net's copper);
- run without `--gdb`, on a board file, or with more than one CPU;
- be reached from another machine (it has no TLS and listens on
  `127.0.0.1` only).

## What GDB cannot do here

- **`monitor` is refused.** GDB's `monitor` reaches Renode's own monitor,
  including `start` and `pause`, which would take time control away from
  `bb`.
- **No reverse execution and no `run`.** Continue and step (also as
  `vCont`) are all GDB needs.
- **One debugger at a time.** A second connection is refused. After you
  detach, another debugger may attach.
- **`kill` does not stop the run.** It detaches, like closing GDB does: the
  breakpoints are removed and the CPU continues. To stop the run, stop
  `bb`. Its Renode stops with it.

## Notes

- **Stepping at a WFI** advances virtual time while the CPU sleeps,
  without moving the program counter, until an interrupt wakes it. A step
  can carry the CPU to the end of a grant; the next step then runs in the
  next grant.
- **After Ctrl-C, the CPU halts at its next slice boundary at which it is
  awake.** Ctrl-C during a long sleep halts at the wake.
- **Packet trace.** `BB_GDB_TRACE=<file>` writes every packet between GDB,
  the proxy and Renode to a file. It is a diagnostic, never an output.

## How it works

Renode has a GDB stub of its own, but `bb` never hands it to you. Used
directly, it breaks `bb`'s time control:

- a step between two grants starts Renode's free-running time loop;
- Ctrl-C pauses the CPU in the middle of a slice and can hang a grant;
- its stop replies race GDB's continue packets.

So `bb` starts the stub on an internal port, takes its only connection
itself, and runs a small proxy in front of it
(`engines/cpu-renode/src/gdb.rs`). In Renode 1.17.0 that internal port
listens on every interface while the run starts, so Renode creates the
stub only for the proxy's own connection. Any other client of that port
is shut down before Renode reads a byte from it, and `bb` reports it
(ADR-008 Amendment 8). The proxy then works like this:

- A continue or a step reaches Renode only when the CPU is parked inside a
  running grant, before the grant's end. A state read confirms this.
- Ctrl-C becomes a switch to single-step mode between two grants, so the
  CPU halts at a slice boundary.
- Detaching removes your breakpoints and lets the CPU run.

The engine, the kernel and the grant protocol are unchanged.

```sh
make gdb-test   # in make test, about 45 s
make gdb        # the full M9 gate
```
