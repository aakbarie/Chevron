//! Gives Chevron for Windows its icon, and the name that the Task Manager and warnings of Windows show.
//!
//! Microsoft's own tool for this needs its C++ tools, which this project does without. The format is short,
//! and both linkers that Rust uses on Windows read it.

use std::path::Path;

const ICON: u16 = 3;
const ICONS: u16 = 14;
const VERSION: u16 = 16;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Made from chevron.svg, in the eight sizes that Windows asks for.
    println!("cargo:rerun-if-changed=packaging/chevron.ico");
    let var = |name: &str| std::env::var(name).expect("Cargo sets this");
    if var("CARGO_CFG_TARGET_OS") != "windows" {
        return;
    }
    let icon = std::fs::read("packaging/chevron.ico").expect("the icon is part of the source");
    let version = ["MAJOR", "MINOR", "PATCH"].map(|part| var(&format!("CARGO_PKG_VERSION_{part}")).parse().expect("a version has three numbers"));
    let file = Path::new(&var("OUT_DIR")).join("chevron.res");
    std::fs::write(&file, resources(&icon, version)).expect("the folder for this belongs to the build");
    println!("cargo:rustc-link-arg-bins={}", file.display());
}

/// Everything that Windows should know about the program, in the format of a `.res` file.
fn resources(icon: &[u8], version: [u16; 3]) -> Vec<u8> {
    // The empty entry at the start says that numbers here have 32 bits.
    let mut out = entry(0, 0, &[]);
    let number = |at: usize, bytes: usize| icon[at..at + bytes].iter().rev().fold(0, |sum, b| sum << 8 | *b as usize);
    let count = number(4, 2);
    // In a program, the list of sizes has the number of each picture instead of its place in the file.
    let mut list = icon[..6].to_vec();
    for n in 0..count {
        let at = 6 + n * 16;
        let id = n as u16 + 1;
        let (size, start) = (number(at + 8, 4), number(at + 12, 4));
        list.extend(&icon[at..at + 12]);
        list.extend(id.to_le_bytes());
        out.extend(entry(ICON, id, &icon[start..start + size]));
    }
    out.extend(entry(ICONS, 1, &list));
    out.extend(entry(VERSION, 1, &about(version)));
    out
}

/// One entry, with its kind and its number.
fn entry(kind: u16, id: u16, data: &[u8]) -> Vec<u8> {
    const MARK: u16 = u16::MAX;
    const ENGLISH: u16 = 0x409;
    let mut out = Vec::new();
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for half in [MARK, kind, MARK, id, 0, 0, 0, if kind == 0 { 0 } else { ENGLISH }, 0, 0, 0, 0] {
        out.extend(half.to_le_bytes());
    }
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
    out
}

/// The name and the version, as the properties of the file show them.
fn about([major, minor, patch]: [u16; 3]) -> Vec<u8> {
    let version = format!("{major}.{minor}.{patch}");
    let mut fixed = Vec::new();
    let (high, low) = ((major as u32) << 16 | minor as u32, (patch as u32) << 16);
    // A mark, the version of this format, the version twice, no flags, Windows, and a program.
    for number in [0xfeef04bd, 0x10000, high, low, high, low, 0x3f, 0, 0x40004, 1, 0, 0, 0u32] {
        fixed.extend(number.to_le_bytes());
    }
    let words = [("FileDescription", "Chevron"), ("ProductName", "Chevron"), ("InternalName", "chevron"), ("OriginalFilename", "chevron.exe"), ("FileVersion", &version), ("ProductVersion", &version)];
    let words: Vec<Vec<u8>> = words.iter().map(|(name, text)| block(name, true, &wide(text), &[])).collect();
    let table = block("StringFileInfo", true, &[], &[block("040904b0", true, &[], &words)]);
    let language = block("VarFileInfo", true, &[], &[block("Translation", false, &[0x09, 0x04, 0xb0, 0x04], &[])]);
    block("VS_VERSION_INFO", false, &fixed, &[table, language])
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// A name, a value and more blocks inside. Each part begins at a multiple of four.
fn block(name: &str, is_text: bool, value: &[u8], inside: &[Vec<u8>]) -> Vec<u8> {
    // Text is counted in letters, everything else in bytes.
    let length = if is_text { value.len() / 2 } else { value.len() };
    let mut out = vec![0, 0];
    out.extend((length as u16).to_le_bytes());
    out.extend((is_text as u16).to_le_bytes());
    out.extend(wide(name));
    for part in std::iter::once(value).chain(inside.iter().map(Vec::as_slice)).filter(|p| !p.is_empty()) {
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(part);
    }
    let whole = out.len() as u16;
    out[..2].copy_from_slice(&whole.to_le_bytes());
    out
}
