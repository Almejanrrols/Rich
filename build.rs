//! Incrusta en `rich.exe` el icono (creado a partir de los PNG de
//! `assets/icon`) y el manifiesto Win32 (controles comunes v6 + DPI awareness).
//!
//! Escribe el directorio de recursos como un objeto COFF y se lo pasa al
//! enlazador, sin necesitar `rc.exe`, `windres` ni crates de compilación.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_MANIFEST: u16 = 24;
const LANG_NEUTRAL: u16 = 0;

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Rich.Icon" version="1.0.0.0" processorArchitecture="*"/>
  <description>Rich - PNG a ICO</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true</dpiAware>
    </windowsSettings>
  </application>
</assembly>
"#;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Some(machine) = Machine::from_env() else {
        println!("cargo:warning=no COFF machine for this target, skipping resources");
        return;
    };
    let manifest_dir = match env::var_os("CARGO_MANIFEST_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => return,
    };

    let mut resources = Vec::new();
    if let Some(icon) = build_icon(&manifest_dir) {
        let images = parse_ico(&icon).expect("el icono generado debe ser un .ico válido");
        for (index, image) in images.iter().enumerate() {
            // Las imágenes se numeran desde uno; el grupo de iconos las referencia así.
            resources.push(Resource {
                kind: RT_ICON,
                name: index as u16 + 1,
                language: LANG_NEUTRAL,
                data: image.data.to_vec(),
            });
        }
        resources.push(Resource {
            kind: RT_GROUP_ICON,
            name: 1,
            language: LANG_NEUTRAL,
            data: group_icon(&images),
        });
    } else {
        println!("cargo:warning=faltan los PNG de assets/icon (16, 32, 64, 128, 256); el .exe no llevará icono");
    }
    resources.push(Resource {
        kind: RT_MANIFEST,
        name: 1,
        language: LANG_NEUTRAL,
        data: MANIFEST.as_bytes().to_vec(),
    });
    resources.sort_by_key(|resource| (resource.kind, resource.name, resource.language));

    let object = build_object(machine, &resources);
    let out_dir = match env::var_os("OUT_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => return,
    };
    let object_path = out_dir.join("rich.rsrc.o");
    fs::write(&object_path, object)
        .unwrap_or_else(|error| panic!("no se pudo escribir {object_path:?}: {error}"));
    println!("cargo:rustc-link-arg={}", object_path.display());
}

/// Empaqueta los cinco PNG de `assets/icon` como un `.ico` multi-resolución.
fn build_icon(manifest_dir: &Path) -> Option<Vec<u8>> {
    let icon_dir = manifest_dir.join("assets").join("icon");
    let sizes: [(u32, &str); 5] = [
        (16, "16.png"),
        (32, "32.png"),
        (64, "64.png"),
        (128, "128.png"),
        (256, "256.png"),
    ];
    let mut images: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());
    for (size, name) in sizes {
        let path = icon_dir.join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        let bytes = fs::read(&path).ok()?;
        if bytes.len() < 8 || bytes[..8] != PNG_SIGNATURE {
            return None;
        }
        images.push((size, bytes));
    }

    let directory_size = 6 + 16 * images.len();
    let mut ico = Vec::new();
    ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // type: icono
    ico.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = directory_size as u32;
    for (size, png) in &images {
        let dimension = if *size == 256 { 0 } else { *size as u8 };
        ico.push(dimension);
        ico.push(dimension);
        ico.push(0); // bColorCount
        ico.push(0); // bReserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
        ico.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
        ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset = offset.checked_add(png.len() as u32)?;
    }
    for (_, png) in &images {
        ico.extend_from_slice(png);
    }
    Some(ico)
}

/// Una imagen del `.ico`, según su directorio.
struct Image<'a> {
    width: u8,
    height: u8,
    colors: u8,
    planes: u16,
    bits: u16,
    data: &'a [u8],
}

/// Lee el directorio de imágenes de un `.ico`.
fn parse_ico(bytes: &[u8]) -> Option<Vec<Image<'_>>> {
    let reserved = read_u16(bytes, 0)?;
    let kind = read_u16(bytes, 2)?;
    let count = read_u16(bytes, 4)?;
    if reserved != 0 || kind != 1 || count == 0 {
        return None;
    }
    let mut images = Vec::with_capacity(count as usize);
    for index in 0..usize::from(count) {
        let entry = 6 + index * 16;
        let size = read_u32(bytes, entry + 8)? as usize;
        let offset = read_u32(bytes, entry + 12)? as usize;
        let data = bytes.get(offset..offset.checked_add(size)?)?;
        if data.is_empty() {
            return None;
        }
        images.push(Image {
            width: *bytes.get(entry)?,
            height: *bytes.get(entry + 1)?,
            colors: *bytes.get(entry + 2)?,
            planes: read_u16(bytes, entry + 4)?,
            bits: read_u16(bytes, entry + 6)?,
            data,
        });
    }
    Some(images)
}

/// Construye el `GRPICONDIR` que enumera todas las imágenes del icono.
fn group_icon(images: &[Image<'_>]) -> Vec<u8> {
    let mut data = Vec::with_capacity(6 + images.len() * 14);
    data.extend_from_slice(&0u16.to_le_bytes()); // reserved
    data.extend_from_slice(&1u16.to_le_bytes()); // type: icon
    data.extend_from_slice(&(images.len() as u16).to_le_bytes());
    for (index, image) in images.iter().enumerate() {
        data.push(image.width);
        data.push(image.height);
        data.push(image.colors);
        data.push(0); // reserved
        data.extend_from_slice(&image.planes.to_le_bytes());
        data.extend_from_slice(&image.bits.to_le_bytes());
        data.extend_from_slice(&(image.data.len() as u32).to_le_bytes());
        data.extend_from_slice(&(index as u16 + 1).to_le_bytes());
    }
    data
}

/// Máquina destino del objeto COFF; debe coincidir con el binario enlazado.
#[derive(Clone, Copy)]
enum Machine {
    X86,
    X64,
    Arm,
    Arm64,
}

impl Machine {
    fn from_env() -> Option<Self> {
        match env::var("CARGO_CFG_TARGET_ARCH").ok()?.as_str() {
            "x86" => Some(Self::X86),
            "x86_64" => Some(Self::X64),
            "arm" => Some(Self::Arm),
            "aarch64" => Some(Self::Arm64),
            _ => None,
        }
    }

    /// `IMAGE_FILE_MACHINE_*`.
    fn id(self) -> u16 {
        match self {
            Self::X86 => 0x014c,
            Self::X64 => 0x8664,
            Self::Arm => 0x01c4,
            Self::Arm64 => 0xaa64,
        }
    }

    /// Reubicación que rellena una dirección de 32 bits relativa a la base de
    /// la imagen, que es lo que guarda el directorio de recursos.
    fn relocation(self) -> u16 {
        match self {
            Self::X86 => 0x0007,   // IMAGE_REL_I386_DIR32NB
            Self::X64 => 0x0003,   // IMAGE_REL_AMD64_ADDR32NB
            Self::Arm => 0x0002,   // IMAGE_REL_ARM_ADDR32NB
            Self::Arm64 => 0x0002, // IMAGE_REL_ARM64_ADDR32NB
        }
    }
}

/// Recurso del directorio: tipo, nombre ordinal, idioma y datos.
struct Resource {
    kind: u16,
    name: u16,
    language: u16,
    data: Vec<u8>,
}

/// Escribe los recursos como un objeto COFF con una única sección `.rsrc`.
fn build_object(machine: Machine, resources: &[Resource]) -> Vec<u8> {
    let mut tree: BTreeMap<u16, BTreeMap<u16, BTreeMap<u16, usize>>> = BTreeMap::new();
    for (index, resource) in resources.iter().enumerate() {
        tree.entry(resource.kind)
            .or_default()
            .entry(resource.name)
            .or_default()
            .insert(resource.language, index);
    }

    // Primero las tablas del directorio: raíz, una por tipo y una por nombre.
    let type_count = tree.len();
    let mut offset = 16 + 8 * type_count;
    let mut type_offsets = Vec::with_capacity(type_count);
    for names in tree.values() {
        type_offsets.push(offset);
        offset += 16 + 8 * names.len();
    }
    let mut name_offsets = Vec::with_capacity(resources.len());
    for names in tree.values() {
        for languages in names.values() {
            name_offsets.push(offset);
            offset += 16 + 8 * languages.len();
        }
    }
    let data_entries = offset;
    let directory_size = data_entries + 16 * resources.len();

    let mut directory = Vec::with_capacity(directory_size);
    write_table_header(&mut directory, type_count as u16);
    for (kind, offset) in tree.keys().zip(&type_offsets) {
        directory.extend_from_slice(&u32::from(*kind).to_le_bytes());
        directory.extend_from_slice(&(0x8000_0000 | *offset as u32).to_le_bytes());
    }
    let mut name_index = 0;
    for names in tree.values() {
        write_table_header(&mut directory, names.len() as u16);
        for (name, offset) in names.keys().zip(&name_offsets[name_index..]) {
            directory.extend_from_slice(&u32::from(*name).to_le_bytes());
            directory.extend_from_slice(&(0x8000_0000 | *offset as u32).to_le_bytes());
        }
        name_index += names.len();
    }
    let mut language_index = 0;
    for names in tree.values() {
        for languages in names.values() {
            write_table_header(&mut directory, languages.len() as u16);
            for language in languages.keys() {
                let entry = data_entries + 16 * language_index;
                directory.extend_from_slice(&u32::from(*language).to_le_bytes());
                directory.extend_from_slice(&(entry as u32).to_le_bytes());
                language_index += 1;
            }
        }
    }
    for resource in resources {
        directory.extend_from_slice(&0u32.to_le_bytes()); // OffsetToData, lo fija una reubicación
        directory.extend_from_slice(&(resource.data.len() as u32).to_le_bytes());
        directory.extend_from_slice(&0u32.to_le_bytes()); // CodePage
        directory.extend_from_slice(&0u32.to_le_bytes()); // Reserved
    }
    debug_assert_eq!(directory.len(), directory_size);

    // Los datos van tras el directorio, alineados a ocho bytes.
    let mut data = Vec::new();
    let mut data_offsets = Vec::with_capacity(resources.len());
    for resource in resources {
        while data.len() % 8 != 0 {
            data.push(0);
        }
        data_offsets.push(data.len());
        data.extend_from_slice(&resource.data);
    }
    let data_start = align8(directory_size);
    directory.resize(data_start, 0);

    let mut relocation_offsets = Vec::with_capacity(resources.len());
    for (index, data_offset) in data_offsets.iter().enumerate() {
        let field = data_entries + 16 * index;
        let address = (data_start + data_offset) as u32;
        directory[field..field + 4].copy_from_slice(&address.to_le_bytes());
        relocation_offsets.push(field as u32);
    }
    directory.extend_from_slice(&data);

    // La sección contiene directorio y datos seguidos; las reubicaciones van fuera.
    let raw = {
        let mut raw = directory;
        while raw.len() % 4 != 0 {
            raw.push(0);
        }
        raw
    };
    let raw_size = raw.len() as u32;
    let raw_pointer = 20 + 40;
    let relocation_pointer = raw_pointer + raw_size as usize;
    let symbol_pointer = relocation_pointer + 10 * resources.len();

    let mut object = Vec::with_capacity(symbol_pointer + 18 * 2 + 4);
    object.extend_from_slice(&machine.id().to_le_bytes()); // Machine
    object.extend_from_slice(&1u16.to_le_bytes()); // NumberOfSections
    object.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    object.extend_from_slice(&(symbol_pointer as u32).to_le_bytes());
    object.extend_from_slice(&2u32.to_le_bytes()); // NumberOfSymbols: la sección y su aux
    object.extend_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    object.extend_from_slice(&0u16.to_le_bytes()); // Characteristics

    // IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_MEM_READ | IMAGE_SCN_ALIGN_4BYTES
    let flags: u32 = 0x4000_0040 | 0x0030_0000;
    object.extend_from_slice(b".rsrc\0\0\0");
    object.extend_from_slice(&raw_size.to_le_bytes()); // VirtualSize
    object.extend_from_slice(&0u32.to_le_bytes()); // VirtualAddress
    object.extend_from_slice(&raw_size.to_le_bytes()); // SizeOfRawData
    object.extend_from_slice(&(raw_pointer as u32).to_le_bytes());
    object.extend_from_slice(&(relocation_pointer as u32).to_le_bytes());
    object.extend_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
    object.extend_from_slice(&(resources.len() as u16).to_le_bytes());
    object.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    object.extend_from_slice(&flags.to_le_bytes());

    object.extend_from_slice(&raw);
    for field in &relocation_offsets {
        object.extend_from_slice(&field.to_le_bytes()); // VirtualAddress
        object.extend_from_slice(&0u32.to_le_bytes()); // SymbolTableIndex: el símbolo .rsrc
        object.extend_from_slice(&machine.relocation().to_le_bytes());
    }

    // El símbolo de sección, con su registro auxiliar que describe la sección.
    object.extend_from_slice(b".rsrc\0\0\0");
    object.extend_from_slice(&0u32.to_le_bytes()); // Value
    object.extend_from_slice(&1i16.to_le_bytes()); // SectionNumber
    object.extend_from_slice(&0u16.to_le_bytes()); // Type
    object.extend_from_slice(&[3, 1]); // IMAGE_SYM_CLASS_STATIC, un auxiliar
    object.extend_from_slice(&raw_size.to_le_bytes());
    object.extend_from_slice(&(resources.len() as u16).to_le_bytes());
    object.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    object.extend_from_slice(&0u32.to_le_bytes()); // CheckSum
    object.extend_from_slice(&0u16.to_le_bytes()); // Number
    object.extend_from_slice(&[0, 0, 0, 0]); // Selection, sin usar

    object.extend_from_slice(&0u32.to_le_bytes()); // Tabla de cadenas vacía
    object
}

/// Escribe la cabecera de una tabla de recursos sin entradas con nombre.
fn write_table_header(out: &mut Vec<u8>, ids: u16) {
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    out.extend_from_slice(&0u16.to_le_bytes()); // MajorVersion
    out.extend_from_slice(&0u16.to_le_bytes()); // MinorVersion
    out.extend_from_slice(&0u16.to_le_bytes()); // NumberOfNamedEntries
    out.extend_from_slice(&ids.to_le_bytes()); // NumberOfIdEntries
}

fn align8(value: usize) -> usize {
    (value + 7) & !7
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}
