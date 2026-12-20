//! Which Renode a run uses, and what follows from it (the Renode 1.17.1
//! trial: branch `p2/r1171-trial`, never merged without an ADR; AGENTS.md
//! "Rules": a Renode upgrade needs an ADR and the gates listed there).
//!
//! bb is pinned to Renode 1.17.0. The trial runs bb on 1.17.1 too, and
//! every 1.17.1 behaviour is selected by the Renode actually used (or by
//! an explicit knob), so that on 1.17.0 bb does exactly what it did:
//!
//! - **The version** is read from the install, not asked of Renode: each
//!   portable package has `Renode.deps.json` beside its `renode` launcher,
//!   whose first `"Renode/<x.y.z>"` key is the release (line 10 in the
//!   1.17.0 and 1.17.1 packages). No process is spawned and nothing is
//!   cached. A launcher without that file (a source build, a wrapper
//!   elsewhere) is taken as the pinned [`PINNED`], with a warning.
//! - **The emulation mode** ([`MODE_ENV`]): Renode 1.17.1 sends a GPIO
//!   event at the next synced state instead of from the pin hook, except
//!   in its `SynchronizedTimers` mode (1.17.1
//!   `ExternalControl/GPIOPort.cs:236-256`; 1.17.0 sends from the hook in
//!   either mode, `:76, 93-103`). By default bb writes `emulation Mode
//!   SynchronizedTimers` into its session on 1.17.1 and later, and no
//!   line on 1.17.0.
//! - **The reconnect** ([`crate::ec::reconnect_py`]) and **the message
//!   limit** ([`message_limit`]) follow the version.

use std::path::Path;

/// A Renode release, `major.minor.patch`. Orders by its fields.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RenodeVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl RenodeVersion {
    pub const fn new(major: u32, minor: u32, patch: u32) -> RenodeVersion {
        RenodeVersion {
            major,
            minor,
            patch,
        }
    }
}

impl std::fmt::Display for RenodeVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// The Renode bb is pinned to (AGENTS.md "Rules"; `cli`'s
/// `platforms::RENODE_VERSION`, which the locks record).
pub const PINNED: RenodeVersion = RenodeVersion::new(1, 17, 0);

/// The first release whose External Control sends GPIO events at the next
/// synced state, has no `RestartConnection` and no receive-thread stack
/// leak (the 1.17.1 report, `docs/research/renode-1.17.1.md`, section 3).
pub const V1_17_1: RenodeVersion = RenodeVersion::new(1, 17, 1);

/// The file beside the launcher that names the release.
pub const DEPS_FILE: &str = "Renode.deps.json";

/// `x.y.z` with three whole numbers, nothing else.
pub fn parse_version(s: &str) -> Option<RenodeVersion> {
    let mut parts = s.split('.');
    let mut next = || -> Option<u32> {
        let p = parts.next()?;
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse().ok()
    };
    let v = RenodeVersion::new(next()?, next()?, next()?);
    parts.next().is_none().then_some(v)
}

/// The release named by the first `"Renode/<x.y.z>"` key of a
/// `Renode.deps.json` text.
pub fn parse_deps(text: &str) -> Option<RenodeVersion> {
    const KEY: &str = "\"Renode/";
    let rest = &text[text.find(KEY)? + KEY.len()..];
    parse_version(&rest[..rest.find('"')?])
}

/// The release of the Renode install that `launcher` (resolved through its
/// symlinks, as the plugin and JIT caches do) belongs to.
pub fn installed(launcher: &Path) -> Result<RenodeVersion, String> {
    let canon = crate::pool::canonical_renode(launcher);
    let dir = canon
        .parent()
        .ok_or_else(|| format!("{} has no directory", canon.display()))?;
    let f = dir.join(DEPS_FILE);
    let text = std::fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))?;
    parse_deps(&text).ok_or_else(|| format!("{}: no \"Renode/<x.y.z>\" key", f.display()))
}

/// [`installed`], or [`PINNED`] with a warning on stderr when the install
/// does not say (so an unknown Renode gets bb's pinned behaviour).
pub fn resolve(launcher: &Path) -> RenodeVersion {
    installed(launcher).unwrap_or_else(|e| {
        eprintln!(
            "bb: the Renode version of {} is not known ({e}); bb assumes the pinned {PINNED}",
            launcher.display()
        );
        PINNED
    })
}

/// The External Control client's message limit on `version`:
/// [`crate::protocol::EC_MESSAGE_LIMIT`] for 1.17.0's receive-thread stack
/// leak, none from 1.17.1 on, which allocates its header buffer once
/// (1.17.1 `ExternalControlSocket.cs:321-323`; 1.17.0 `:268-272`).
pub fn message_limit(version: RenodeVersion) -> Option<u64> {
    (version < V1_17_1).then_some(crate::protocol::EC_MESSAGE_LIMIT)
}

/// Renode's emulation modes (`Emulation.EmulationMode`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EmulationMode {
    /// Renode's default.
    SynchronizedIO,
    /// GPIO events sent from the pin hook on 1.17.1 (and time-domain
    /// events handled at once).
    SynchronizedTimers,
}

impl EmulationMode {
    /// The name the monitor takes (`emulation Mode <name>`).
    pub fn as_str(self) -> &'static str {
        match self {
            EmulationMode::SynchronizedIO => "SynchronizedIO",
            EmulationMode::SynchronizedTimers => "SynchronizedTimers",
        }
    }
}

impl std::fmt::Display for EmulationMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The emulation mode knob: `auto` (the default; also an empty value),
/// `off`, `SynchronizedTimers` or `SynchronizedIO` ([`mode_for`]).
pub const MODE_ENV: &str = "BB_RENODE_EMULATION_MODE";

/// What [`MODE_ENV`] asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ModeChoice {
    /// `SynchronizedTimers` from 1.17.1 on, no line before.
    #[default]
    Auto,
    /// No line on any version (reproduces 1.17.1's deferred events).
    Off,
    /// This mode's line on any version.
    Set(EmulationMode),
    /// A value that is none of these; [`mode_for`] refuses it, so the
    /// engine fails at its start.
    Invalid(String),
}

impl ModeChoice {
    pub fn parse(v: &str) -> ModeChoice {
        match v.trim() {
            "" | "auto" => ModeChoice::Auto,
            "off" => ModeChoice::Off,
            "SynchronizedTimers" => ModeChoice::Set(EmulationMode::SynchronizedTimers),
            "SynchronizedIO" => ModeChoice::Set(EmulationMode::SynchronizedIO),
            other => ModeChoice::Invalid(other.to_string()),
        }
    }

    /// [`MODE_ENV`], [`ModeChoice::Auto`] when unset.
    pub fn from_env() -> ModeChoice {
        std::env::var_os(MODE_ENV).map_or(ModeChoice::Auto, |v| {
            ModeChoice::parse(&v.to_string_lossy())
        })
    }
}

/// The mode whose `emulation Mode` line the session gets on `version`, or
/// `None` for no line.
pub fn mode_for(
    version: RenodeVersion,
    choice: &ModeChoice,
) -> Result<Option<EmulationMode>, String> {
    match choice {
        ModeChoice::Auto => Ok((version >= V1_17_1).then_some(EmulationMode::SynchronizedTimers)),
        ModeChoice::Off => Ok(None),
        ModeChoice::Set(m) => Ok(Some(*m)),
        ModeChoice::Invalid(v) => Err(format!(
            "{MODE_ENV}={v:?}: expected auto, off, SynchronizedTimers or SynchronizedIO"
        )),
    }
}

/// The session line for `mode` (with its newline), empty for `None`.
pub fn mode_line(mode: Option<EmulationMode>) -> String {
    mode.map_or_else(String::new, |m| format!("emulation Mode {m}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The head of each installed package's `Renode.deps.json` (lines
    /// 1-11; the key at line 10), and a later key that must not win.
    const DEPS_1170: &str = "{\n  \"runtimeTarget\": {\n    \"name\": \".NETCoreApp,Version=v8.0/linux-x64\",\n    \"signature\": \"\"\n  },\n  \"compilationOptions\": {},\n  \"targets\": {\n    \".NETCoreApp,Version=v8.0\": {},\n    \".NETCoreApp,Version=v8.0/linux-x64\": {\n      \"Renode/1.17.0\": {\n        \"dependencies\": {\n";
    const DEPS_1171: &str = "{\n  \"runtimeTarget\": {\n    \"name\": \".NETCoreApp,Version=v10.0/linux-x64\",\n    \"signature\": \"\"\n  },\n  \"compilationOptions\": {},\n  \"targets\": {\n    \".NETCoreApp,Version=v10.0\": {},\n    \".NETCoreApp,Version=v10.0/linux-x64\": {\n      \"Renode/1.17.1\": {\n        \"dependencies\": {\n          \"x\": \"Renode/9.9.9\"\n";

    #[test]
    fn parses_the_installed_packages() {
        assert_eq!(parse_deps(DEPS_1170), Some(PINNED));
        assert_eq!(parse_deps(DEPS_1171), Some(V1_17_1));
        assert_eq!(PINNED.to_string(), "1.17.0");
        assert_eq!(V1_17_1.to_string(), "1.17.1");
    }

    #[test]
    fn refuses_what_is_not_a_version() {
        assert_eq!(parse_deps("{\"targets\": {}}"), None, "no key");
        assert_eq!(parse_deps("\"Renode/1.17.0"), None, "no closing quote");
        for bad in [
            "",
            "1.17",
            "1.17.0.1",
            "1..0",
            "1.17.x",
            "v1.17.0",
            "1.17.0-rc",
            " 1.17.0",
            "+1.17.0",
        ] {
            assert_eq!(parse_version(bad), None, "{bad:?}");
        }
        assert_eq!(parse_version("2.0.10"), Some(RenodeVersion::new(2, 0, 10)));
    }

    #[test]
    fn versions_order_by_their_fields() {
        assert!(PINNED < V1_17_1);
        assert!(RenodeVersion::new(1, 17, 9) < RenodeVersion::new(1, 18, 0));
        assert!(RenodeVersion::new(1, 99, 0) < RenodeVersion::new(2, 0, 0));
        assert!(RenodeVersion::new(1, 16, 9) < PINNED);
    }

    /// The version comes from the file beside the launcher's target, so a
    /// symlinked launcher (`~/.local/bin/renode`) reads its install's; a
    /// launcher without the file, or with a file without the key, is not
    /// known and resolves to [`PINNED`].
    #[test]
    fn reads_the_file_beside_the_canonical_launcher() {
        let root = std::env::temp_dir().join(format!("bb-renode-version-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let inst = root.join("opt/renode-1.17.1");
        let bin = root.join("bin");
        std::fs::create_dir_all(&inst).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(inst.join("renode"), "").unwrap();
        std::fs::write(inst.join(DEPS_FILE), DEPS_1171).unwrap();
        std::os::unix::fs::symlink(inst.join("renode"), bin.join("renode")).unwrap();
        // A decoy beside the link must not be read.
        std::fs::write(bin.join(DEPS_FILE), DEPS_1170).unwrap();
        assert_eq!(installed(&bin.join("renode")), Ok(V1_17_1));
        assert_eq!(resolve(&inst.join("renode")), V1_17_1);

        let none = root.join("none");
        std::fs::create_dir_all(&none).unwrap();
        std::fs::write(none.join("renode"), "").unwrap();
        let e = installed(&none.join("renode")).unwrap_err();
        assert!(e.contains(DEPS_FILE), "{e}");
        assert_eq!(resolve(&none.join("renode")), PINNED);
        std::fs::write(none.join(DEPS_FILE), "{}").unwrap();
        let e = installed(&none.join("renode")).unwrap_err();
        assert!(e.contains("no \"Renode/<x.y.z>\" key"), "{e}");
        assert_eq!(resolve(&none.join("renode")), PINNED);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mode_knob_values() {
        assert_eq!(ModeChoice::parse("auto"), ModeChoice::Auto);
        assert_eq!(ModeChoice::parse(""), ModeChoice::Auto);
        assert_eq!(ModeChoice::parse(" off\n"), ModeChoice::Off);
        assert_eq!(
            ModeChoice::parse("SynchronizedTimers"),
            ModeChoice::Set(EmulationMode::SynchronizedTimers)
        );
        assert_eq!(
            ModeChoice::parse("SynchronizedIO"),
            ModeChoice::Set(EmulationMode::SynchronizedIO)
        );
        assert_eq!(
            ModeChoice::parse("synchronizedtimers"),
            ModeChoice::Invalid("synchronizedtimers".into())
        );
        assert_eq!(ModeChoice::default(), ModeChoice::Auto);
    }

    /// The design's table: on 1.17.0 no line unless the knob names a mode
    /// (main's session), on 1.17.1 `SynchronizedTimers` unless `off`.
    #[test]
    fn mode_for_each_version_and_choice() {
        use EmulationMode::{SynchronizedIO as Io, SynchronizedTimers as Timers};
        let later = RenodeVersion::new(1, 18, 0);
        for (choice, v1170, v1171) in [
            (ModeChoice::Auto, None, Some(Timers)),
            (ModeChoice::Off, None, None),
            (ModeChoice::Set(Timers), Some(Timers), Some(Timers)),
            (ModeChoice::Set(Io), Some(Io), Some(Io)),
        ] {
            assert_eq!(mode_for(PINNED, &choice), Ok(v1170), "{choice:?} on 1.17.0");
            assert_eq!(
                mode_for(V1_17_1, &choice),
                Ok(v1171),
                "{choice:?} on 1.17.1"
            );
            assert_eq!(mode_for(later, &choice), Ok(v1171), "{choice:?} on 1.18.0");
        }
        let e = mode_for(PINNED, &ModeChoice::Invalid("x".into())).unwrap_err();
        assert!(
            e.contains(MODE_ENV) && e.contains("SynchronizedTimers"),
            "{e}"
        );
        assert_eq!(mode_line(None), "");
        assert_eq!(
            mode_line(Some(Timers)),
            "emulation Mode SynchronizedTimers\n"
        );
    }

    #[test]
    fn message_limit_by_version() {
        assert_eq!(
            message_limit(PINNED),
            Some(crate::protocol::EC_MESSAGE_LIMIT)
        );
        assert_eq!(
            message_limit(RenodeVersion::new(1, 16, 0)),
            Some(crate::protocol::EC_MESSAGE_LIMIT)
        );
        assert_eq!(message_limit(V1_17_1), None);
    }
}
