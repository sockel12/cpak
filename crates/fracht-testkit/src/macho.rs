//! Small Mach-O files with load commands and nothing else, for tests that
//! have fracht read what programs and libraries for macOS load, and the
//! changes `install_name_tool` makes to them. No system can run them.

use fracht_core::macho::{
    self, Cpu, FileKind, Image, Load, LoadKind, MachO, MachOError, MacosVersion,
};

const MH_MAGIC_64: u32 = 0xfeed_facf;
const FAT_MAGIC: u32 = 0xcafe_babe;
const LC_REQ_DYLD: u32 = 0x8000_0000;
const LC_ID_DYLIB: u32 = 0xd;
const LC_RPATH: u32 = 0x1c | LC_REQ_DYLD;
const LC_BUILD_VERSION: u32 = 0x32;
/// The macOS that the files of [`program`] and [`library`] are built for.
pub const MIN_MACOS: MacosVersion = MacosVersion(0x000e_0000);

/// A library with the install name `id` that loads `loads` and looks in `rpaths`.
pub fn library(id: &str, loads: &[&str], rpaths: &[&str]) -> Vec<u8> {
    write_thin(&image(FileKind::Library, Some(id), loads, rpaths))
}

/// A program that loads `loads` and looks in `rpaths`.
pub fn program(loads: &[&str], rpaths: &[&str]) -> Vec<u8> {
    write_thin(&image(FileKind::Program, None, loads, rpaths))
}

/// The image of [`library`] or [`program`]: for Apple silicon, loading
/// each of `loads` normally, or weakly if it starts with `weak:`.
pub fn image(kind: FileKind, id: Option<&str>, loads: &[&str], rpaths: &[&str]) -> Image {
    let loads = loads
        .iter()
        .map(|name| match name.strip_prefix("weak:") {
            Some(name) => Load { name: name.to_owned(), kind: LoadKind::Weak },
            None => Load { name: (*name).to_owned(), kind: LoadKind::Normal },
        })
        .collect();
    Image {
        cpu: Cpu::ARM64,
        kind,
        id: id.map(str::to_owned),
        loads,
        rpaths: rpaths.iter().map(|rpath| (*rpath).to_owned()).collect(),
        min_macos: Some(MIN_MACOS),
    }
}

/// A universal file of `images`.
pub fn universal(images: &[Image]) -> Vec<u8> {
    write(&MachO { universal: true, images: images.to_vec() })
}

pub fn write(file: &MachO) -> Vec<u8> {
    if !file.universal {
        return file.images.first().map(write_thin).unwrap_or_default();
    }
    let slices: Vec<(Cpu, Vec<u8>)> =
        file.images.iter().map(|image| (image.cpu, write_thin(image))).collect();
    let mut bytes = Vec::new();
    bytes.extend(FAT_MAGIC.to_be_bytes());
    bytes.extend((slices.len() as u32).to_be_bytes());
    let mut offset = 8 + 20 * slices.len();
    for (cpu, slice) in &slices {
        for value in [cpu.kind, cpu.subtype, offset as u32, slice.len() as u32, 0] {
            bytes.extend(value.to_be_bytes());
        }
        offset += slice.len();
    }
    for (_, slice) in slices {
        bytes.extend(slice);
    }
    bytes
}

fn string_command(command: u32, fields: u32, text: &str) -> Vec<u8> {
    let size = (fields as usize + text.len() + 1).div_ceil(8) * 8;
    let mut bytes = Vec::new();
    bytes.extend(command.to_le_bytes());
    bytes.extend((size as u32).to_le_bytes());
    bytes.extend(fields.to_le_bytes());
    bytes.resize(fields as usize, 0);
    bytes.extend(text.as_bytes());
    bytes.resize(size, 0);
    bytes
}

fn load_command(kind: LoadKind) -> u32 {
    match kind {
        LoadKind::Normal => 0xc,
        LoadKind::Weak => 0x18 | LC_REQ_DYLD,
        LoadKind::Reexport => 0x1f | LC_REQ_DYLD,
        LoadKind::Lazy => 0x20,
        LoadKind::Upward => 0x23 | LC_REQ_DYLD,
    }
}

fn write_thin(image: &Image) -> Vec<u8> {
    let mut commands = Vec::new();
    if let Some(id) = &image.id {
        commands.push(string_command(LC_ID_DYLIB, 24, id));
    }
    for load in &image.loads {
        commands.push(string_command(load_command(load.kind), 24, &load.name));
    }
    for rpath in &image.rpaths {
        commands.push(string_command(LC_RPATH, 12, rpath));
    }
    if let Some(version) = image.min_macos {
        let mut command = Vec::new();
        for value in [LC_BUILD_VERSION, 24, 1, version.0, version.0, 0] {
            command.extend(value.to_le_bytes());
        }
        commands.push(command);
    }
    let kind = match image.kind {
        FileKind::Program => 2,
        FileKind::Library => 6,
        FileKind::Bundle => 8,
        FileKind::Other => 1,
    };
    let size: usize = commands.iter().map(Vec::len).sum();
    let mut bytes = Vec::new();
    for value in [
        MH_MAGIC_64,
        image.cpu.kind,
        image.cpu.subtype,
        kind,
        commands.len() as u32,
        size as u32,
        0,
        0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(commands.concat());
    bytes
}

/// What `install_name_tool` with `args` makes of `bytes`, or its message.
pub fn install_name_tool(bytes: &[u8], args: &[String]) -> Result<Vec<u8>, String> {
    let mut file = macho::read(bytes).map_err(|error: MachOError| error.to_string())?;
    let mut options = args.iter();
    while let Some(option) = options.next() {
        let mut value = || options.next().cloned().ok_or(format!("{option} needs a value"));
        match option.as_str() {
            "-id" => {
                let id = value()?;
                for image in file.images.iter_mut().filter(|image| image.kind == FileKind::Library)
                {
                    image.id = Some(id.clone());
                }
            }
            "-change" => {
                let (from, to) = (value()?, value()?);
                for load in file.images.iter_mut().flat_map(|image| &mut image.loads) {
                    if load.name == from {
                        load.name.clone_from(&to);
                    }
                }
            }
            "-delete_rpath" => {
                let rpath = value()?;
                for image in &mut file.images {
                    let Some(at) = image.rpaths.iter().position(|known| *known == rpath) else {
                        return Err(format!(
                            "no LC_RPATH load command with path: {rpath} found, required for \
                             specified option \"-delete_rpath {rpath}\""
                        ));
                    };
                    image.rpaths.remove(at);
                }
            }
            _ => {}
        }
    }
    Ok(write(&file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fracht_reads_what_is_written_and_what_install_name_tool_changed() {
        let bytes =
            library("/opt/a/liba.dylib", &["@rpath/libb.dylib", "weak:/x/libw.dylib"], &["/opt"]);
        let file = macho::read(&bytes).unwrap();
        let image = file.image(Cpu::ARM64).unwrap();
        assert_eq!(image.id.as_deref(), Some("/opt/a/liba.dylib"));
        assert_eq!(image.loads[1].kind, LoadKind::Weak);
        assert_eq!(image.min_macos, Some(MIN_MACOS));
        let args: Vec<String> = [
            "-id",
            "@rpath/liba.dylib",
            "-change",
            "@rpath/libb.dylib",
            "@loader_path/libb.dylib",
            "-delete_rpath",
            "/opt",
            "f",
        ]
        .map(str::to_owned)
        .to_vec();
        let changed = macho::read(&install_name_tool(&bytes, &args).unwrap()).unwrap();
        let image = &changed.images[0];
        assert_eq!(image.id.as_deref(), Some("@rpath/liba.dylib"));
        assert_eq!(image.loads[0].name, "@loader_path/libb.dylib");
        assert!(image.rpaths.is_empty());
        assert!(
            install_name_tool(&bytes, &["-delete_rpath".to_owned(), "/no".to_owned()]).is_err()
        );

        let intel = Image { cpu: Cpu::X86_64, ..image.clone() };
        let both = macho::read(&universal(&[intel, image.clone()])).unwrap();
        assert!(
            both.universal && both.image(Cpu::X86_64).is_some() && both.image(Cpu::ARM64).is_some()
        );
    }
}
