//! Firmware image identity (ADR-008 D5, Phase 1 M6).
//!
//! The hash of an image of kind `elf` is the sha256 of its loadable content,
//! not of the file: two builds of the same sources differ in their debug
//! information (the build path, ADR-008 Context 5) while the bytes the
//! simulator loads are the same. `bb flash` records it in `bb.toml`
//! `[targets]`, `bb run` checks it and copies it into `run.json`.
//!
//! The hashed stream (`spec/project.md` section 1) is, in this order:
//!
//! 1. the 15 bytes `bb-elf-image/0\n`;
//! 2. for each `PT_LOAD` program header with `p_filesz > 0`, sorted by
//!    `p_paddr` (then `p_offset`): `p_paddr` and `p_filesz` as u64
//!    little-endian, then the segment's `p_filesz` file bytes;
//! 3. the entry point `e_entry` as u64 little-endian.
//!
//! `p_paddr` is the load address (an initialised-data segment is loaded at
//! its flash address); the zero fill past `p_filesz` is implied by
//! `p_memsz` and is the program's to clear, so it is not part of the image.
//! ELF32 and ELF64, little- and big-endian, are read; anything else is an
//! error.

/// `sha256:<hex>` of the ELF image (module doc).
pub fn elf_image_hash(bytes: &[u8]) -> Result<String, String> {
    let segs = elf_load_segments(bytes)?;
    let mut stream = Vec::with_capacity(bytes.len() + 64);
    stream.extend_from_slice(b"bb-elf-image/0\n");
    for s in &segs.segments {
        stream.extend_from_slice(&s.paddr.to_le_bytes());
        stream.extend_from_slice(&(s.data.len() as u64).to_le_bytes());
        stream.extend_from_slice(s.data);
    }
    stream.extend_from_slice(&segs.entry.to_le_bytes());
    Ok(format!("sha256:{}", bbpkg::sha256::hex_digest(&stream)))
}

pub struct Segment<'a> {
    pub paddr: u64,
    pub data: &'a [u8],
}

pub struct LoadImage<'a> {
    pub entry: u64,
    pub segments: Vec<Segment<'a>>,
}

/// The `PT_LOAD` segments with file content, in load-address order.
pub fn elf_load_segments(b: &[u8]) -> Result<LoadImage<'_>, String> {
    if b.len() < 16 || !b.starts_with(b"\x7fELF") {
        return Err("not an ELF file".into());
    }
    let class64 = match b[4] {
        1 => false,
        2 => true,
        c => return Err(format!("ELF class {c} (expected 1 or 2)")),
    };
    let le = match b[5] {
        1 => true,
        2 => false,
        d => return Err(format!("ELF data encoding {d} (expected 1 or 2)")),
    };
    let rd = |off: usize, n: usize| -> Result<u64, String> {
        let s = b
            .get(off..off + n)
            .ok_or_else(|| format!("truncated ELF (reading {n} bytes at {off})"))?;
        let mut v: u64 = 0;
        for i in 0..n {
            let byte = if le { s[n - 1 - i] } else { s[i] };
            v = (v << 8) | u64::from(byte);
        }
        Ok(v)
    };
    let (entry, phoff, phentsize, phnum) = if class64 {
        (rd(24, 8)?, rd(32, 8)?, rd(54, 2)?, rd(56, 2)?)
    } else {
        (rd(24, 4)?, rd(28, 4)?, rd(42, 2)?, rd(44, 2)?)
    };
    let min_ent = if class64 { 56 } else { 32 };
    if phnum > 0 && phentsize < min_ent {
        return Err(format!(
            "ELF program header entries of {phentsize} bytes (at least {min_ent})"
        ));
    }
    let mut segments = Vec::new();
    let mut keyed = Vec::new();
    for k in 0..phnum {
        let h = usize::try_from(phoff + k * phentsize).map_err(|_| "ELF offset overflow")?;
        let p_type = rd(h, 4)?;
        if p_type != 1 {
            continue; // PT_LOAD only
        }
        let (offset, paddr, filesz) = if class64 {
            (rd(h + 8, 8)?, rd(h + 24, 8)?, rd(h + 32, 8)?)
        } else {
            (rd(h + 4, 4)?, rd(h + 12, 4)?, rd(h + 16, 4)?)
        };
        if filesz == 0 {
            continue;
        }
        let start = usize::try_from(offset).map_err(|_| "ELF offset overflow")?;
        let end = start
            .checked_add(usize::try_from(filesz).map_err(|_| "ELF size overflow")?)
            .ok_or("ELF size overflow")?;
        let data = b
            .get(start..end)
            .ok_or_else(|| format!("PT_LOAD segment at file offset {offset} runs past the file"))?;
        keyed.push((paddr, offset, data));
    }
    if keyed.is_empty() {
        return Err("the ELF file has no PT_LOAD segment with content".into());
    }
    keyed.sort_by_key(|&(p, o, _)| (p, o));
    for (paddr, _, data) in keyed {
        segments.push(Segment { paddr, data });
    }
    Ok(LoadImage { entry, segments })
}

/// The function symbols of an ELF image's `.symtab` (ADR-017 D11): the
/// board inspector names the halted PC with them. `(address, name, size)`
/// with the Thumb bit cleared, sorted by address, then name.
#[derive(Clone, Debug, Default)]
pub struct Symbols {
    funcs: Vec<(u64, String, u64)>,
}

/// The function symbols (`STT_FUNC`, defined in a section, not absolute)
/// of `elf`'s
/// `.symtab` and its string table. An `Err` is reported as a warning by
/// `inspect::prepare`, which then uses `Symbols::default()` (no symbol).
pub fn elf_symbols(b: &[u8]) -> Result<Symbols, String> {
    if b.len() < 16 || !b.starts_with(b"\x7fELF") {
        return Err("not an ELF file".into());
    }
    let class64 = match b[4] {
        1 => false,
        2 => true,
        c => return Err(format!("ELF class {c} (expected 1 or 2)")),
    };
    let le = match b[5] {
        1 => true,
        2 => false,
        d => return Err(format!("ELF data encoding {d} (expected 1 or 2)")),
    };
    // Every offset is taken from the file, so `base + rel` is checked: an
    // offset near `u64::MAX` is an error, never an overflow (D11: a symbol
    // problem never fails the run).
    let rd = |base: u64, rel: u64, n: u64| -> Result<u64, String> {
        let off = base
            .checked_add(rel)
            .ok_or_else(|| "ELF offset overflow".to_string())?;
        let start = usize::try_from(off).map_err(|_| "ELF offset overflow".to_string())?;
        let len = usize::try_from(n).map_err(|_| "ELF size overflow".to_string())?;
        let s = start
            .checked_add(len)
            .and_then(|end| b.get(start..end))
            .ok_or_else(|| format!("truncated ELF (reading {n} bytes at {off})"))?;
        let mut v: u64 = 0;
        for i in 0..s.len() {
            let byte = if le { s[s.len() - 1 - i] } else { s[i] };
            v = (v << 8) | u64::from(byte);
        }
        Ok(v)
    };
    let (shoff, shentsize, shnum) = if class64 {
        (rd(0, 40, 8)?, rd(0, 58, 2)?, rd(0, 60, 2)?)
    } else {
        (rd(0, 32, 4)?, rd(0, 46, 2)?, rd(0, 48, 2)?)
    };
    let min_ent = if class64 { 64 } else { 40 };
    if shnum == 0 || shoff == 0 {
        return Err("the ELF file has no section headers".into());
    }
    if shentsize < min_ent {
        return Err(format!(
            "ELF section header entries of {shentsize} bytes (at least {min_ent})"
        ));
    }
    // (type, offset, size, link, entsize) of section k.
    let section = |k: u64| -> Result<(u64, u64, u64, u64, u64), String> {
        let h = shoff
            .checked_add(k.checked_mul(shentsize).ok_or("ELF offset overflow")?)
            .ok_or("ELF offset overflow")?;
        Ok(if class64 {
            (
                rd(h, 4, 4)?,
                rd(h, 24, 8)?,
                rd(h, 32, 8)?,
                rd(h, 40, 4)?,
                rd(h, 56, 8)?,
            )
        } else {
            (
                rd(h, 4, 4)?,
                rd(h, 16, 4)?,
                rd(h, 20, 4)?,
                rd(h, 24, 4)?,
                rd(h, 36, 4)?,
            )
        })
    };
    const SHT_SYMTAB: u64 = 2;
    let mut symtab = None;
    for k in 0..shnum {
        let sec = section(k)?;
        if sec.0 == SHT_SYMTAB {
            symtab = Some(sec);
            break;
        }
    }
    let Some((_, off, size, link, entsize)) = symtab else {
        return Err("the ELF file has no .symtab (a stripped image)".into());
    };
    let sym_ent = if class64 { 24 } else { 16 };
    if entsize < sym_ent {
        return Err(format!(
            "ELF symbol entries of {entsize} bytes (at least {sym_ent})"
        ));
    }
    let (_, str_off, str_size, _, _) = section(link)?;
    let strtab = usize::try_from(str_off)
        .ok()
        .zip(usize::try_from(str_size).ok())
        .and_then(|(o, n)| b.get(o..o.checked_add(n)?))
        .ok_or("the .symtab string table runs past the file")?;
    let name_at = |i: u64| -> Option<String> {
        let rest = strtab.get(usize::try_from(i).ok()?..)?;
        let end = rest.iter().position(|&c| c == 0)?;
        std::str::from_utf8(&rest[..end]).ok().map(str::to_string)
    };
    const STT_FUNC: u64 = 2;
    let mut funcs = Vec::new();
    for k in 0..size / entsize {
        let e = k
            .checked_mul(entsize)
            .and_then(|x| off.checked_add(x))
            .ok_or("ELF offset overflow")?;
        let (name, value, sz, info, shndx) = if class64 {
            (
                rd(e, 0, 4)?,
                rd(e, 8, 8)?,
                rd(e, 16, 8)?,
                rd(e, 4, 1)?,
                rd(e, 6, 2)?,
            )
        } else {
            (
                rd(e, 0, 4)?,
                rd(e, 4, 4)?,
                rd(e, 8, 4)?,
                rd(e, 12, 1)?,
                rd(e, 14, 2)?,
            )
        };
        // Defined in a section: not undefined (0), not absolute or
        // another reserved index (0xff00 and up; Zephyr's linker defines
        // `vfprintf = 1` as an absolute FUNC).
        if info & 0xf != STT_FUNC || shndx == 0 || shndx >= 0xff00 {
            continue;
        }
        let Some(n) = name_at(name).filter(|n| !n.is_empty()) else {
            continue;
        };
        funcs.push((value & !1, n, sz));
    }
    funcs.sort();
    funcs.dedup();
    Ok(Symbols { funcs })
}

impl Symbols {
    /// "name" or "name+0x<offset>": the function symbol with the greatest
    /// address at or below `pc` (the Thumb bit cleared), within its size
    /// when it has one; ties by name. `None` outside every function.
    pub fn describe(&self, pc: u32) -> Option<String> {
        let pc = u64::from(pc) & !1;
        let i = self.funcs.partition_point(|(a, _, _)| *a <= pc);
        let top = self.funcs[..i].last()?.0;
        // The first name at that address (the list is sorted by name there).
        let (addr, name, size) = self.funcs[..i].iter().find(|(a, _, _)| *a == top)?;
        let off = pc - addr;
        if *size != 0 && off >= *size {
            return None;
        }
        Some(if off == 0 {
            name.clone()
        } else {
            format!("{name}+0x{off:x}")
        })
    }

    /// The number of function symbols.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.funcs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.funcs.is_empty()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A minimal little-endian ELF32 with the given PT_LOAD segments
    /// (`(paddr, bytes)`) and entry point, plus `junk` bytes after them that
    /// no segment covers (debug information, say).
    pub fn tiny_elf(segs: &[(u32, &[u8])], entry: u32, junk: &[u8]) -> Vec<u8> {
        let phoff = 52u32;
        let mut data_off = phoff + 32 * segs.len() as u32;
        let mut f = vec![0u8; 52];
        f[..4].copy_from_slice(b"\x7fELF");
        f[4] = 1; // ELF32
        f[5] = 1; // little-endian
        f[6] = 1;
        f[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
        f[18..20].copy_from_slice(&40u16.to_le_bytes()); // EM_ARM
        f[20..24].copy_from_slice(&1u32.to_le_bytes());
        f[24..28].copy_from_slice(&entry.to_le_bytes());
        f[28..32].copy_from_slice(&phoff.to_le_bytes());
        f[40..42].copy_from_slice(&52u16.to_le_bytes());
        f[42..44].copy_from_slice(&32u16.to_le_bytes());
        f[44..46].copy_from_slice(&(segs.len() as u16).to_le_bytes());
        let mut body = Vec::new();
        for (paddr, bytes) in segs {
            let mut ph = [0u8; 32];
            ph[0..4].copy_from_slice(&1u32.to_le_bytes());
            ph[4..8].copy_from_slice(&data_off.to_le_bytes());
            ph[8..12].copy_from_slice(&paddr.to_le_bytes());
            ph[12..16].copy_from_slice(&paddr.to_le_bytes());
            ph[16..20].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
            ph[20..24].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
            f.extend_from_slice(&ph);
            body.extend_from_slice(bytes);
            data_off += bytes.len() as u32;
        }
        f.extend_from_slice(&body);
        f.extend_from_slice(junk);
        f
    }

    #[test]
    fn image_hash_covers_load_bytes_and_entry_only() {
        let a = tiny_elf(&[(0x1000, b"code"), (0x2000, b"data")], 0x1001, b"debug-a");
        let b = tiny_elf(&[(0x1000, b"code"), (0x2000, b"data")], 0x1001, b"debug-bb");
        assert_eq!(elf_image_hash(&a).unwrap(), elf_image_hash(&b).unwrap());
        // Segment order in the file does not matter; addresses do.
        let c = tiny_elf(&[(0x2000, b"data"), (0x1000, b"code")], 0x1001, b"");
        assert_eq!(elf_image_hash(&a).unwrap(), elf_image_hash(&c).unwrap());
        let d = tiny_elf(&[(0x1000, b"code"), (0x2000, b"datA")], 0x1001, b"");
        let e = tiny_elf(&[(0x1000, b"code"), (0x2000, b"data")], 0x1003, b"");
        let f = tiny_elf(&[(0x1000, b"code"), (0x2004, b"data")], 0x1001, b"");
        for x in [&d, &e, &f] {
            assert_ne!(elf_image_hash(&a).unwrap(), elf_image_hash(x).unwrap());
        }
        // The stream, spelled out.
        let mut s = b"bb-elf-image/0\n".to_vec();
        for (p, d) in [(0x1000u64, b"code"), (0x2000u64, b"data")] {
            s.extend_from_slice(&p.to_le_bytes());
            s.extend_from_slice(&4u64.to_le_bytes());
            s.extend_from_slice(d);
        }
        s.extend_from_slice(&0x1001u64.to_le_bytes());
        assert_eq!(
            elf_image_hash(&a).unwrap(),
            format!("sha256:{}", bbpkg::sha256::hex_digest(&s))
        );
    }

    /// ADR-017 D11: the PC's symbol from `.symtab`, on the committed E1
    /// image (no DWARF): GDB places a breakpoint on `regulator_disable`
    /// (0x37b0) after its prologue, at 0x37b4.
    #[test]
    fn symbols_of_the_e1_image() {
        let elf = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../examples/dial-me-spinner/firmware/prebuilt/led_rail.elf"),
        )
        .unwrap();
        let s = elf_symbols(&elf).unwrap();
        assert!(s.len() > 100, "{} function symbols", s.len());
        assert_eq!(s.describe(0x37b4).as_deref(), Some("regulator_disable+0x4"));
        assert_eq!(s.describe(0x37b0).as_deref(), Some("regulator_disable"));
        // The Thumb bit of a PC is cleared (a PC never has it; an address
        // taken from a function pointer does).
        assert_eq!(s.describe(0x37b1).as_deref(), Some("regulator_disable"));
        assert_eq!(s.describe(0x3750).as_deref(), Some("regulator_enable"));
        // Below every function: none.
        assert_eq!(s.describe(0), None);
    }

    /// An ELF without `.symtab` (a stripped image) gives an error, which
    /// `prepare` turns into a warning and no symbol; the empty table names
    /// nothing.
    #[test]
    fn symbols_without_a_symtab() {
        let a = tiny_elf(&[(0x1000, b"code")], 0x1001, b"");
        assert!(elf_symbols(&a).is_err());
        assert!(elf_symbols(b"MZ").is_err());
        assert_eq!(Symbols::default().describe(0x1000), None);
    }

    /// Offsets taken from the file near `u64::MAX` are errors, never an
    /// overflow (ADR-017 D11: a symbol problem never fails the run; a debug
    /// build would panic on an unchecked addition): a section header table
    /// at `u64::MAX - 8`, and a `.symtab` whose `sh_offset` is there.
    #[test]
    fn symbols_with_offsets_near_the_top() {
        // A 64-bit ELF header: class 2, little-endian, e_shoff at 40,
        // e_shentsize at 58, e_shnum at 60.
        let header = |shoff: u64, shnum: u16| {
            let mut f = vec![0u8; 64];
            f[..4].copy_from_slice(b"\x7fELF");
            f[4] = 2;
            f[5] = 1;
            f[6] = 1;
            f[40..48].copy_from_slice(&shoff.to_le_bytes());
            f[58..60].copy_from_slice(&64u16.to_le_bytes());
            f[60..62].copy_from_slice(&shnum.to_le_bytes());
            f
        };
        // Past the file: an error.
        let e = elf_symbols(&header(u64::MAX - 8, 1)).unwrap_err();
        assert!(e.contains("truncated ELF"), "{e}");
        // So close to the top that the first field's address (`e_shoff +
        // 4`) does not fit in a u64: an error too, where an unchecked
        // addition panicked in a debug build.
        for shoff in [u64::MAX - 3, u64::MAX - 2, u64::MAX] {
            let e = elf_symbols(&header(shoff, 1)).unwrap_err();
            assert!(e.contains("ELF offset overflow"), "{shoff}: {e}");
        }
        // One section header at 64: SHT_SYMTAB with sh_offset u64::MAX - 8,
        // sh_size 48, sh_link 0 (itself as the string table), sh_entsize 24.
        let mut f = header(64, 1);
        let mut sh = [0u8; 64];
        sh[4..8].copy_from_slice(&2u32.to_le_bytes());
        sh[24..32].copy_from_slice(&(u64::MAX - 8).to_le_bytes());
        sh[32..40].copy_from_slice(&48u64.to_le_bytes());
        sh[56..64].copy_from_slice(&24u64.to_le_bytes());
        f.extend_from_slice(&sh);
        assert!(elf_symbols(&f).is_err());
        // The same with the string table in range: the symbol entries lie
        // past the file, an error and no panic.
        let mut g = header(64, 2);
        sh[40..44].copy_from_slice(&1u32.to_le_bytes());
        g.extend_from_slice(&sh);
        let mut st = [0u8; 64];
        st[24..32].copy_from_slice(&0u64.to_le_bytes());
        st[32..40].copy_from_slice(&16u64.to_le_bytes());
        g.extend_from_slice(&st);
        assert!(elf_symbols(&g).is_err());
    }

    /// The rule on a hand-made table: the greatest address at or below the
    /// PC, within the symbol's size; ties by name; a size of 0 is unbounded.
    #[test]
    fn symbols_rule() {
        let s = Symbols {
            funcs: vec![
                (0x100, "alpha".into(), 0x10),
                (0x200, "a_alias".into(), 0),
                (0x200, "b_name".into(), 0x20),
            ],
        };
        assert_eq!(s.describe(0x100).as_deref(), Some("alpha"));
        assert_eq!(s.describe(0x10e).as_deref(), Some("alpha+0xe"));
        assert_eq!(s.describe(0x110), None, "past alpha's size");
        assert_eq!(s.describe(0x204).as_deref(), Some("a_alias+0x4"));
        assert_eq!(s.describe(0xff), None);
    }

    #[test]
    fn image_hash_refuses_non_images() {
        assert!(elf_image_hash(b"\x7fELF not really an image").is_err());
        assert!(elf_image_hash(b"MZ").is_err());
        assert!(elf_image_hash(&tiny_elf(&[], 0, b"")).is_err());
    }
}
