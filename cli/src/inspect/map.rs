//! The inspector's map (ADR-017 D4, D5, D8, D11): every board net and part
//! pin of `board.bbm`, and the kernel net whose value each one shows.
//!
//! - An analog net shows its deck node through the inspector's own analog
//!   output `#inspect:<node>` (D5); a net on node `0` is ground (0 V by
//!   definition).
//! - A digital-only net (ADR-014 D4) shows its driver's kernel net, which is
//!   what its readers are bound to.
//! - An MCU or device pin also has its own kernel net (`U10.P1.04`), and an
//!   MCU output with an output enable its `#oe` net (ADR-009 D5).
//! - A pin a bench open fault moved off its net shows its own node.
//!
//! Built once, before any engine starts, from data the elaboration already
//! holds; it never fails (a pin it cannot place has no kernel net).

use std::collections::{BTreeMap, BTreeSet};

use bbcore::board::Board as Bbm;

use crate::devices::{Bind, CPU, DEVICES};
use crate::elab::InspectScope;

/// The prefix of the inspector's analog outputs (D5).
pub const INSPECT_PREFIX: &str = "#inspect:";

/// The kernel net of the inspector's analog output for a deck node.
pub fn inspect_net(node: &str) -> String {
    format!("{INSPECT_PREFIX}{}", node.to_ascii_lowercase())
}

pub struct InspectMap {
    pub boards: Vec<MapBoard>,
    /// By board net (display name).
    pub nets: BTreeMap<String, MapNet>,
    /// By (board, reference, pin number).
    pub pins: BTreeMap<(String, String, String), MapPin>,
    pub parts: Vec<MapPart>,
    /// The kernel nets the probe copies, sorted.
    pub kernel_nets: Vec<String>,
    /// A package-limit assertion's name -> (board, reference, pin).
    pub limit_pins: BTreeMap<String, (String, String, String)>,
    /// The CPU target (`main:U10`).
    pub(crate) target: String,
    /// The CPU engine's pin names -> their kernel nets (the pending edges
    /// of D4 are by engine pin).
    pub(crate) cpu_kernel: BTreeMap<String, String>,
    /// An analog assertion's kernel net -> the board nets of its deck node
    /// (D8: a tied net in a system run included).
    pub(crate) assert_nets: BTreeMap<String, Vec<String>>,
    /// A digital kernel net -> the board nets it shows (sorted): the nets
    /// of the MCU and device pins bound to it (its own net, or the `#oe`
    /// net of a pin), and the digital-only nets it drives (D11's
    /// `expect[].nets`, so that an edge on `U10.P1.04` names
    /// `LED_PWR_EN`).
    pub(crate) digital_nets: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetScope {
    Analog,
    DigitalOnly,
    OutOfScope,
    Unconnected,
    Ground,
}

impl NetScope {
    pub fn as_str(self) -> &'static str {
        match self {
            NetScope::Analog => "analog",
            NetScope::DigitalOnly => "digital_only",
            NetScope::OutOfScope => "out_of_scope",
            NetScope::Unconnected => "unconnected",
            NetScope::Ground => "ground",
        }
    }
}

pub struct MapBoard {
    pub name: String,
    /// The board's ground net (display name).
    pub ground: String,
    /// The root `.kicad_sch` (D9), if one was found.
    pub root: Option<std::path::PathBuf>,
    /// The board's parts from `board.bbm`, for the drawing and the
    /// cross-check.
    pub parts: bb_kicad::check::Parts,
}

pub struct MapNet {
    pub board: String,
    pub scope: NetScope,
    /// The lower-case deck node.
    pub node: Option<String>,
    /// The kernel net whose value the net shows (`#inspect:<node>`, or a
    /// digital-only net's driver).
    pub kernel: Option<String>,
    pub why: Option<String>,
}

pub struct MapPin {
    pub name: String,
    pub net: Option<String>,
    /// An MCU or device pin's own kernel net (`U10.P1.04`).
    pub kernel: Option<String>,
    /// Its output enable's kernel net (`U10.P0.06#oe`), when bound.
    pub oe: Option<String>,
    /// The node a bench open fault moved it onto (`bb_fault0`); its value
    /// is then `#inspect:<that node>`, never its net's (D5).
    pub fault_node: Option<String>,
}

pub struct MapPart {
    pub board: String,
    pub reference: String,
    /// "analog", "out_of_scope", "not_simulated", "cpu" or "device".
    pub status: String,
    pub why: Option<String>,
}

/// The map of a project run. `target` is the CPU target (`main:U10`),
/// `binds` the run's kernel bindings and `assert_nodes` the analog nets
/// the assertions read, `(kernel net, SPICE node)`.
pub fn build(
    bbm: &Bbm,
    scope: &InspectScope,
    binds: &[Bind],
    target: &str,
    assert_nodes: &[(String, String)],
) -> InspectMap {
    let (tb, tref) = target.split_once(':').unwrap_or(("", target));

    // Boards and their parts (a virtual instance has no symbol: it is not
    // drawn and not cross-checked).
    let mut boards = Vec::new();
    for b in &bbm.boards {
        let mut parts = bb_kicad::check::Parts::new();
        for i in bbm
            .instances
            .iter()
            .filter(|i| i.board == b.id && !i.is_virtual)
        {
            let pins = i
                .pins
                .iter()
                .map(|p| (p.number.clone(), p.net.clone()))
                .collect();
            parts.insert(
                i.reference.clone(),
                bb_kicad::check::PartPins {
                    sheet: i.sheet.clone(),
                    pins,
                },
            );
        }
        boards.push(MapBoard {
            name: b.id.clone(),
            ground: b.ground.clone(),
            root: None,
            parts,
        });
    }

    // Nets.
    let mut nets = BTreeMap::new();
    for n in &bbm.nets {
        let node = scope.nodes.get(&n.name).cloned();
        let (scope_of, kernel, why) = if node.as_deref() == Some("0") {
            (NetScope::Ground, None, None)
        } else if let Some(node) = &node {
            (NetScope::Analog, Some(inspect_net(node)), None)
        } else if let Some(d) = scope.digital_only.get(&n.name) {
            (NetScope::DigitalOnly, Some(d.clone()), None)
        } else {
            let why = scope
                .out_of_scope
                .get(&n.name)
                .cloned()
                .unwrap_or_else(|| "not in the run".to_string());
            let s = if n.unconnected {
                NetScope::Unconnected
            } else {
                NetScope::OutOfScope
            };
            (s, None, Some(why))
        };
        nets.insert(
            n.name.clone(),
            MapNet {
                board: n.board.clone(),
                scope: scope_of,
                node,
                kernel,
                why,
            },
        );
    }

    // The CPU's and the devices' pins: engine pin name -> kernel net.
    let mut cpu_kernel: BTreeMap<String, String> = BTreeMap::new();
    let mut oe_nets: BTreeSet<String> = BTreeSet::new();
    let mut dev_kernel: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut dev_refs: BTreeSet<String> = BTreeSet::new();
    for b in binds {
        if b.engine == CPU {
            if b.pin.ends_with("#oe") {
                oe_nets.insert(b.net.clone());
            } else if !b.pin.contains('#') {
                cpu_kernel.entry(b.pin.clone()).or_insert(b.net.clone());
            }
        } else if b.engine == DEVICES {
            if let Some((r, p)) = b.pin.split_once('.') {
                dev_refs.insert(r.to_string());
                dev_kernel
                    .entry((r.to_string(), p.to_string()))
                    .or_insert(b.net.clone());
            }
        }
    }

    // Pins.
    let mut pins = BTreeMap::new();
    for i in &bbm.instances {
        let is_target = i.board == tb && i.reference == tref;
        let is_dev = i.board == tb && dev_refs.contains(&i.reference);
        for p in &i.pins {
            // A kernel net only for a pin whose name is unique on its part
            // (a pin name shared by several pads, GND, is never bound).
            let unique = i.pins.iter().filter(|x| x.name == p.name).count() == 1;
            let kernel = if !unique {
                None
            } else if is_target {
                cpu_kernel.get(&p.name).cloned()
            } else if is_dev {
                dev_kernel
                    .get(&(i.reference.clone(), p.name.clone()))
                    .cloned()
            } else {
                None
            };
            let oe = kernel
                .as_ref()
                .map(|k| format!("{k}#oe"))
                .filter(|k| oe_nets.contains(k));
            let key = (i.board.clone(), i.reference.clone(), p.number.clone());
            let fault_node = scope.opened.get(&key).map(|n| n.to_ascii_lowercase());
            pins.insert(
                key,
                MapPin {
                    name: p.name.clone(),
                    net: p.net.clone(),
                    kernel,
                    oe,
                    fault_node,
                },
            );
        }
    }

    // Parts and their run status.
    let mut parts = Vec::new();
    for i in &bbm.instances {
        let key = (i.board.clone(), i.reference.clone());
        let (status, why) = if i.board == tb && i.reference == tref {
            ("cpu".to_string(), None)
        } else if i.is_virtual || (i.board == tb && dev_refs.contains(&i.reference)) {
            ("device".to_string(), None)
        } else if let Some((s, w)) = scope.parts.get(&key) {
            (s.clone(), w.clone())
        } else if i.status != "ok" {
            (
                "not_simulated".to_string(),
                Some(match &i.reason {
                    Some(r) => format!("{}: {r}", i.status),
                    None => i.status.clone(),
                }),
            )
        } else {
            (
                "not_simulated".to_string(),
                Some("not in the run (its board is not simulated)".to_string()),
            )
        };
        parts.push(MapPart {
            board: i.board.clone(),
            reference: i.reference.clone(),
            status,
            why,
        });
    }

    // The kernel nets the probe copies.
    let mut kernel_nets: BTreeSet<String> = BTreeSet::new();
    for n in nets.values() {
        kernel_nets.extend(n.kernel.iter().cloned());
    }
    for p in pins.values() {
        kernel_nets.extend(p.kernel.iter().cloned());
        kernel_nets.extend(p.oe.iter().cloned());
        kernel_nets.extend(p.fault_node.iter().map(|n| inspect_net(n)));
    }

    // An analog assertion's kernel net -> the board nets on its node.
    let mut by_node: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (name, node) in &scope.nodes {
        by_node.entry(node.as_str()).or_default().push(name.clone());
    }
    let mut assert_nets = BTreeMap::new();
    for (k, node) in assert_nodes {
        let lower = node.to_ascii_lowercase();
        let on = by_node.get(lower.as_str()).cloned().unwrap_or_default();
        assert_nets.insert(k.clone(), on);
    }

    // A digital kernel net -> the board nets it shows.
    let mut digital: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for p in pins.values() {
        let Some(net) = &p.net else { continue };
        for k in p.kernel.iter().chain(p.oe.iter()) {
            digital.entry(k.clone()).or_default().insert(net.clone());
        }
    }
    for (name, n) in &nets {
        if let (NetScope::DigitalOnly, Some(k)) = (n.scope, &n.kernel) {
            digital.entry(k.clone()).or_default().insert(name.clone());
        }
    }
    let digital_nets = digital
        .into_iter()
        .map(|(k, v)| (k, v.into_iter().collect()))
        .collect();

    InspectMap {
        boards,
        nets,
        pins,
        parts,
        kernel_nets: kernel_nets.into_iter().collect(),
        limit_pins: scope.limit_pins.clone(),
        target: target.to_string(),
        cpu_kernel,
        assert_nets,
        digital_nets,
    }
}

impl InspectMap {
    /// The board nets a kernel net an assertion reads shows: an analog
    /// net's by its deck node, a digital net's by the pins and the
    /// digital-only nets bound to it; none when it reaches no board net.
    pub(crate) fn board_nets_of(&self, kernel: &str) -> Vec<String> {
        let mut v: Vec<String> = self.assert_nets.get(kernel).cloned().unwrap_or_default();
        if let Some(d) = self.digital_nets.get(kernel) {
            v.extend(d.iter().cloned());
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The front end and the kernel bindings of a project run (no engine
    /// starts): `run`'s own path up to its engine bindings, enough for the
    /// map (MCU and device pins; a fast run has no `#oe` or state pins).
    pub(crate) fn project_map(args: &[&str]) -> (crate::FrontEnd, Vec<Bind>, InspectMap) {
        let v: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let a = crate::parse_args(&v).unwrap();
        let fe = crate::front_end(&a).unwrap();
        let board = &fe.board;
        let part = board
            .parts
            .iter()
            .find(|p| p.reference == fe.target)
            .unwrap();
        let mcu: Vec<&crate::board::PinBinding> = board
            .pins
            .iter()
            .filter(|p| p.part == part.reference)
            .collect();
        let dev: Vec<&crate::board::PinBinding> = board
            .pins
            .iter()
            .filter(|p| p.part != part.reference)
            .collect();
        let loads = crate::load_glue(board, &mcu).unwrap();
        let direct = crate::devices::direct_inputs(board);
        let binds = crate::engine_binds(
            &mcu,
            &dev,
            &loads,
            &direct,
            &fe.stimulus,
            &board.digital_only,
        );
        let fi = fe.inspect.as_ref().unwrap();
        let bbm = Bbm::parse(&std::fs::read_to_string(fi.dir.join("board.bbm")).unwrap()).unwrap();
        let nodes = fe.assert_nodes.clone().unwrap_or_default();
        let map = build(&bbm, &fi.scope, &binds, &fi.target, &nodes);
        (fe, binds, map)
    }

    fn repo(p: &str) -> String {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(p)
            .to_string_lossy()
            .into_owned()
    }

    /// ADR-017 G1: the map of E1 cold. The bench's 59 `[analog] nets` are
    /// in scope: `GND` is ground (node 0) and the other 58 are analog, each
    /// shown through its own `#inspect:` output; every other net is out of
    /// the scope (or an unconnected pin's) with its reason. U10's bound
    /// pins have their kernel nets.
    #[test]
    fn map_of_e1_cold() {
        let dir = repo("examples/dial-me-spinner");
        let (fe, _, map) = project_map(&[
            "--project",
            &dir,
            "--bench",
            &format!("{dir}/bench/cold.toml"),
            "--for",
            "1ms",
            "--out",
            "/nonexistent",
        ]);
        assert_eq!(map.target, "main:U10");
        let fi = fe.inspect.as_ref().unwrap();
        let analog: Vec<&String> = map
            .nets
            .iter()
            .filter(|(_, n)| n.scope == NetScope::Analog)
            .map(|(k, _)| k)
            .collect();
        assert_eq!(analog.len(), 58, "{analog:?}");
        assert_eq!(map.nets["GND"].scope, NetScope::Ground);
        assert_eq!(map.nets["GND"].node.as_deref(), Some("0"));
        assert_eq!(map.nets["GND"].kernel, None);
        assert_eq!(map.nets["VLED"].kernel.as_deref(), Some("#inspect:vled"));
        assert_eq!(fi.scope.nodes["+3V3"], "n3v3");
        assert_eq!(map.nets["+3V3"].kernel.as_deref(), Some("#inspect:n3v3"));
        for (name, n) in &map.nets {
            match n.scope {
                NetScope::Analog | NetScope::Ground => assert!(n.why.is_none(), "{name}"),
                NetScope::OutOfScope | NetScope::Unconnected => {
                    let why = n.why.as_deref().unwrap_or_default();
                    assert!(!why.is_empty(), "{name}");
                    if n.scope == NetScope::OutOfScope {
                        assert_eq!(why, "outside the bench's [analog] nets", "{name}");
                    }
                }
                NetScope::DigitalOnly => panic!("{name}: E1 has no digital-only net"),
            }
        }
        assert_eq!(map.nets.len(), 142);
        assert_eq!(
            map.nets
                .values()
                .filter(|n| n.scope == NetScope::Unconnected)
                .count(),
            22
        );
        // U10's bound pins: P1.04 (pad 56), P0.06 (pad 22), P0.02 (pad 11)
        // and VDD (pad 28); the others have no kernel net.
        let pin = |r: &str, n: &str| &map.pins[&("main".into(), r.into(), n.into())];
        assert_eq!(pin("U10", "56").kernel.as_deref(), Some("U10.P1.04"));
        assert_eq!(pin("U10", "22").kernel.as_deref(), Some("U10.P0.06"));
        assert_eq!(pin("U10", "11").kernel.as_deref(), Some("U10.P0.02"));
        assert_eq!(pin("U10", "28").kernel.as_deref(), Some("U10.VDD"));
        assert_eq!(pin("U10", "1").kernel, None);
        assert_eq!(pin("U10", "56").oe, None, "fast: no #oe");
        assert_eq!(pin("U10", "56").net.as_deref(), Some("LED_PWR_EN"));
        assert_eq!(map.pins.len(), 657);
        // The kernel nets: the 58 analog outputs and U10's four pins.
        assert_eq!(map.kernel_nets.len(), 62, "{:?}", map.kernel_nets);
        assert!(map.kernel_nets.windows(2).all(|w| w[0] < w[1]));
        // Parts: U10 the CPU, U2 (the TPS22917) in the deck, J11 not
        // simulated (no model), BZ1 unmodelled.
        let part = |r: &str| map.parts.iter().find(|p| p.reference == r).unwrap();
        assert_eq!(part("U10").status, "cpu");
        assert_eq!(part("U2").status, "analog");
        assert_eq!(part("BZ1").status, "not_simulated");
        assert_eq!(part("J11").status, "not_simulated");
        assert_eq!(map.parts.len(), 201);
        assert_eq!(map.boards.len(), 1);
        assert_eq!(map.boards[0].ground, "GND");
        assert_eq!(map.boards[0].parts.len(), 201);
        // No assertion in this run.
        assert!(map.assert_nets.is_empty() && map.limit_pins.is_empty());
    }

    /// ADR-017 G1, review note 1.5: `examples/bench` at
    /// `bench/stimulus.toml`, whose open fault moves C1.1 off its net onto
    /// its own node `bb_fault<k>`: the pin shows that node (an `#inspect:`
    /// kernel net of its own), never its net's.
    #[test]
    fn map_of_a_bench_open_fault() {
        let dir = repo("examples/bench");
        let elf = std::env::temp_dir().join(format!("bb-inspect-map-{}.elf", std::process::id()));
        std::fs::write(
            &elf,
            crate::image::tests::tiny_elf(&[(0x0800_0000, b"code")], 0x0800_0001, b""),
        )
        .unwrap();
        let (fe, _, map) = project_map(&[
            "--project",
            &dir,
            "--bench",
            &format!("{dir}/bench/stimulus.toml"),
            "--image",
            &format!("U1={}", elf.display()),
            "--for",
            "1ms",
            "--out",
            "/nonexistent",
        ]);
        let _ = std::fs::remove_file(&elf);
        let fi = fe.inspect.as_ref().unwrap();
        let opened: Vec<_> = fi.scope.opened.iter().collect();
        assert_eq!(opened.len(), 1, "{opened:?}");
        let ((b, r, n), node) = opened[0];
        assert_eq!((b.as_str(), r.as_str(), n.as_str()), ("main", "C1", "1"));
        assert!(node.starts_with("bb_fault"), "{node}");
        let p = &map.pins[&("main".into(), "C1".into(), "1".into())];
        assert_eq!(p.fault_node.as_deref(), Some(node.as_str()));
        assert!(map.kernel_nets.contains(&inspect_net(node)));
        // The other pin of C1 shows its net as usual.
        let p2 = &map.pins[&("main".into(), "C1".into(), "2".into())];
        assert_eq!(p2.fault_node, None);
        // The MCU's pins: U1.PA5 drives TRIG, U1.PB0 reads BTN.
        let mcu = |n: &str| {
            map.pins
                .iter()
                .find(|((_, r, _), p)| r == "U1" && p.name == n)
                .map(|(_, p)| p.kernel.clone())
                .unwrap()
        };
        assert_eq!(mcu("PA5").as_deref(), Some("U1.PA5"));
        assert_eq!(mcu("PB0").as_deref(), Some("U1.PB0"));
    }

    /// ADR-017 D11 (Amendment 1): `board.json`'s `expect[].nets` are board
    /// nets for every kind, and `kernel_nets` the kernel nets the
    /// assertion reads. On E1 cold with `asserts/e1.toml`, the edges on
    /// `U10.P1.04` and `U10.P0.06` name `LED_PWR_EN` and the MCU's data
    /// net, never a kernel net, so the page lists LSW-2 and FW-6.4 on
    /// their pins.
    #[test]
    fn expect_nets_are_board_nets() {
        let dir = repo("examples/dial-me-spinner");
        let file = format!("{dir}/asserts/e1.toml");
        let (fe, _, map) = project_map(&[
            "--project",
            &dir,
            "--bench",
            &format!("{dir}/bench/cold.toml"),
            "--assert",
            &file,
            "--for",
            "1ms",
            "--out",
            "/nonexistent",
        ]);
        // The specs as the run passes them to `prepare`: resolved by the
        // elaboration, their nets the kernel's.
        let specs = &fe.asserts;
        assert_eq!(specs.len(), 6);
        // P0.06's board net (U10 pin 22).
        let data = map.pins[&("main".into(), "U10".into(), "22".into())]
            .net
            .clone()
            .unwrap();
        assert_eq!(data, "LED_DIN_MCU");
        let strs = |j: &bbcore::cjson::Json, k: &str| -> Vec<String> {
            j.get(k)
                .unwrap()
                .as_arr()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect()
        };
        let by: BTreeMap<String, bbcore::cjson::Json> = specs
            .iter()
            .map(|s| (s.name.clone(), crate::inspect::expect_json(&map, s)))
            .collect();
        // (name, nets, ref_nets, kernel_nets)
        type Want<'a> = (&'a str, &'a [&'a str], &'a [&'a str], &'a [&'a str]);
        let want: [Want; 6] = [
            (
                "LSW-3",
                &["/LED ring/LED_DIN"],
                &["VLED"],
                &["/LED ring/LED_DIN", "VLED"],
            ),
            (
                "LSW-2",
                &["VLED", "LED_PWR_EN"],
                &[],
                &["VLED", "U10.P1.04"],
            ),
            ("LED-DATA-V4", &["VLED", &data], &[], &["VLED", "U10.P0.06"]),
            (
                "FW-6.4-level",
                &["LED_PWR_EN", &data],
                &[],
                &["U10.P1.04", "U10.P0.06"],
            ),
            (
                "FW-6.4-on",
                &["LED_PWR_EN", &data],
                &[],
                &["U10.P1.04", "U10.P0.06"],
            ),
            ("FW-6.4-off", &["LED_PWR_EN"], &[], &["U10.P1.04"]),
        ];
        for (name, nets, refs, kernel) in want {
            let j = &by[name];
            assert_eq!(strs(j, "nets"), nets, "{name}");
            assert_eq!(strs(j, "ref_nets"), refs, "{name}");
            assert_eq!(strs(j, "kernel_nets"), kernel, "{name}");
            for n in strs(j, "nets").iter().chain(&strs(j, "ref_nets")) {
                assert!(map.nets.contains_key(n), "{name}: {n} is a board net");
            }
        }
        // The map behind it: a CPU pin's kernel net names its board net.
        assert_eq!(map.board_nets_of("U10.P1.04"), ["LED_PWR_EN"]);
        assert!(map.board_nets_of("no-such-net").is_empty());
    }
}
