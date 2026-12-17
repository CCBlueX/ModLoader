//! Shared Linux `/proc/<pid>/maps` and ELF symbol lookup helpers for HotSpot attach and native injection.

use std::fs::File;
use std::path::{Path, PathBuf};

use object::{File as ObjectFile, Object, ObjectSegment, ObjectSymbol, ReadCache};

/// Parses one line of `/proc/<pid>/maps` into `(start_address, file_offset, mapped_path)`.
///
/// @agent kimi-k3.1-pro
/// @agent gemini-4-neon
pub(crate) fn parse_mapping(line: &str) -> Option<(u64, u64, PathBuf)> {
    let mut fields = line.splitn(6, ' ');
    let range = fields.next()?;
    fields.next()?;
    let offset = fields.next()?;
    fields.next()?;
    fields.next()?;
    let path = fields.next()?.trim();
    if path.is_empty() {
        return None;
    }
    Some((
        u64::from_str_radix(range.split_once('-')?.0, 16).ok()?,
        u64::from_str_radix(offset, 16).ok()?,
        PathBuf::from(path),
    ))
}

/// The virtual address of a defined symbol in a mapped ELF file, searching `.dynsym` then `.symtab`.
///
/// @agent deepseek-v4.1-flash
/// @agent kimi-k3.1-pro
/// @agent gemini-4-neon
pub(crate) fn symbol_address(file: &Path, start: u64, name: &str) -> Option<u64> {
    let cache = ReadCache::new(File::open(file).ok()?);
    let elf = ObjectFile::parse(&cache).ok()?;
    let symbol = elf
        .dynamic_symbols()
        .find(|symbol| symbol.is_definition() && symbol.name() == Ok(name))
        .or_else(|| {
            elf.symbols()
                .find(|symbol| symbol.is_definition() && symbol.name() == Ok(name))
        })?;
    let vaddr = elf
        .segments()
        .find(|segment| segment.file_range().0 == 0)
        .map_or(0, |segment| segment.address());
    Some(start.wrapping_sub(vaddr).wrapping_add(symbol.address()))
}
