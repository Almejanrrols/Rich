//! Validación de PNG y empaquetado directo de un `.ico` multi-resolución.
//!
//! El `.ico` resultante incrusta los PNG originales tal cual, sin decodificar,
//! reescalar ni tocar el canal alfa. Solo se leen la firma y el IHDR para
//! comprobar dimensiones y que el archivo sea un PNG íntegro.

pub const MAX_ICON_SIDE: u32 = 256;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PngInfo {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    /// La firma, la estructura de chunks o el CRC no son válidos.
    InvalidPng,
    /// PNG válido, pero ancho y alto no coinciden.
    NotSquare { width: u32, height: u32 },
    /// PNG válido y cuadrado, pero algún lado supera 256 px.
    TooLarge { width: u32, height: u32 },
    /// PNG válido que no es cuadrado y además supera 256 px.
    NotSquareTooLarge { width: u32, height: u32 },
}

/// Comprueba que `bytes` sea un PNG íntegro y apto para un icono.
pub fn analyze_png(bytes: &[u8]) -> Result<PngInfo, Issue> {
    let (width, height) = parse_png_dimensions(bytes).map_err(|_| Issue::InvalidPng)?;

    let square = width == height;
    let fits = width <= MAX_ICON_SIDE && height <= MAX_ICON_SIDE;
    match (square, fits) {
        (true, true) => Ok(PngInfo { width, height }),
        (false, true) => Err(Issue::NotSquare { width, height }),
        (true, false) => Err(Issue::TooLarge { width, height }),
        (false, false) => Err(Issue::NotSquareTooLarge { width, height }),
    }
}

/// Lee las dimensiones del IHDR después de validar todos los chunks y sus CRC.
fn parse_png_dimensions(bytes: &[u8]) -> Result<(u32, u32), ()> {
    if bytes.len() < 8 + 12 + 13 + 12 || &bytes[..8] != PNG_SIGNATURE {
        return Err(());
    }

    let mut pos = 8usize;
    let mut dimensions: Option<(u32, u32)> = None;
    let mut saw_idat = false;
    let mut saw_iend = false;
    let mut chunk_index = 0usize;

    while pos + 12 <= bytes.len() {
        let length = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]) as usize;
        let kind = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let data_end = data_start.checked_add(length).ok_or(())?;
        let crc_end = data_end.checked_add(4).ok_or(())?;
        if crc_end > bytes.len() {
            return Err(());
        }

        let expected_crc = u32::from_be_bytes([
            bytes[data_end],
            bytes[data_end + 1],
            bytes[data_end + 2],
            bytes[data_end + 3],
        ]);
        let actual_crc = crc32(&bytes[pos + 4..data_end]);
        if actual_crc != expected_crc {
            return Err(());
        }

        if chunk_index == 0 {
            if kind != b"IHDR" || length != 13 {
                return Err(());
            }
            let data = &bytes[data_start..data_end];
            let width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
            let height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
            let bit_depth = data[8];
            let color_type = data[9];
            let compression = data[10];
            let filter = data[11];
            let interlace = data[12];

            let depth_ok = match color_type {
                0 => matches!(bit_depth, 1 | 2 | 4 | 8 | 16),
                2 | 4 | 6 => matches!(bit_depth, 8 | 16),
                3 => matches!(bit_depth, 1 | 2 | 4 | 8),
                _ => false,
            };
            if width == 0
                || height == 0
                || width > 0x7FFF_FFFF
                || height > 0x7FFF_FFFF
                || !depth_ok
                || compression != 0
                || filter != 0
                || interlace > 1
            {
                return Err(());
            }
            dimensions = Some((width, height));
        } else if kind == b"IHDR" {
            // Un segundo IHDR no es válido.
            return Err(());
        } else if kind == b"IDAT" {
            saw_idat = true;
        } else if kind == b"IEND" {
            if length != 0 {
                return Err(());
            }
            saw_iend = true;
            pos = crc_end;
            break;
        }

        pos = crc_end;
        chunk_index += 1;
    }

    if saw_iend && saw_idat && pos == bytes.len() {
        dimensions.ok_or(())
    } else {
        Err(())
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IconImage<'a> {
    pub width: u16,
    pub height: u16,
    /// Contenido íntegro del archivo PNG, sin modificar.
    pub png: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IcoError {
    NoImages,
    TooManyImages,
    InvalidImage,
    TooLarge,
}

/// Construye un `.ico` con formato PNG incrustado (compatible con Windows Vista+).
///
/// Estructura: `ICONDIR` (6 bytes) + N × `ICONDIRENTRY` (16 bytes) + PNG crudos.
pub fn pack_ico(images: &[IconImage<'_>]) -> Result<Vec<u8>, IcoError> {
    if images.is_empty() {
        return Err(IcoError::NoImages);
    }
    if images.len() > u16::MAX as usize {
        return Err(IcoError::TooManyImages);
    }

    let directory_size = 6usize
        .checked_add(images.len().checked_mul(16).ok_or(IcoError::TooManyImages)?)
        .ok_or(IcoError::TooManyImages)?;
    let total_png: usize = images
        .iter()
        .try_fold(0usize, |acc, image| acc.checked_add(image.png.len()))
        .ok_or(IcoError::TooLarge)?;
    let total_size = directory_size.checked_add(total_png).ok_or(IcoError::TooLarge)?;
    if total_size > u32::MAX as usize {
        return Err(IcoError::TooLarge);
    }

    for image in images {
        if image.width == 0
            || image.height == 0
            || image.width > MAX_ICON_SIDE as u16
            || image.height > MAX_ICON_SIDE as u16
            || image.width != image.height
            || image.png.len() < PNG_SIGNATURE.len()
            || image.png[..8] != PNG_SIGNATURE
            || image.png.len() > u32::MAX as usize
        {
            return Err(IcoError::InvalidImage);
        }
    }

    let mut out = Vec::with_capacity(total_size);

    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type: icono
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());

    let mut offset = directory_size as u32;
    for image in images {
        // En el formato ICO, 256 se codifica como 0.
        let width_byte = if image.width == 256 { 0 } else { image.width as u8 };
        let height_byte = if image.height == 256 { 0 } else { image.height as u8 };
        let size = image.png.len() as u32;

        out.push(width_byte);
        out.push(height_byte);
        out.push(0); // bColorCount: sin paleta (32 bpp)
        out.push(0); // bReserved
        out.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
        out.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
        out.extend_from_slice(&size.to_le_bytes()); // dwBytesInRes
        out.extend_from_slice(&offset.to_le_bytes()); // dwImageOffset

        offset = offset.checked_add(size).ok_or(IcoError::TooLarge)?;
    }

    for image in images {
        out.extend_from_slice(image.png);
    }

    debug_assert_eq!(out.len(), total_size);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc_input = Vec::from(&kind[..]);
        crc_input.extend_from_slice(data);
        out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
        out
    }

    /// PNG mínimo válido a nivel estructural (no se decodifica la imagen).
    fn png(width: u32, height: u32, seed: u8) -> Vec<u8> {
        let mut out = Vec::from(PNG_SIGNATURE);
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // RGBA de 8 bits
        out.extend_from_slice(&chunk(b"IHDR", &ihdr));
        out.extend_from_slice(&chunk(b"IDAT", &[seed; 17]));
        out.extend_from_slice(&chunk(b"IEND", &[]));
        out
    }

    fn u16_at(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    #[test]
    fn accepts_square_pngs_up_to_256() {
        assert_eq!(analyze_png(&png(32, 32, 1)), Ok(PngInfo { width: 32, height: 32 }));
        assert_eq!(analyze_png(&png(256, 256, 2)), Ok(PngInfo { width: 256, height: 256 }));
        assert_eq!(analyze_png(&png(1, 1, 3)), Ok(PngInfo { width: 1, height: 1 }));
    }

    #[test]
    fn rejects_non_square_or_oversized() {
        assert_eq!(
            analyze_png(&png(64, 32, 4)),
            Err(Issue::NotSquare { width: 64, height: 32 })
        );
        assert_eq!(
            analyze_png(&png(512, 512, 5)),
            Err(Issue::TooLarge { width: 512, height: 512 })
        );
        assert_eq!(
            analyze_png(&png(300, 128, 6)),
            Err(Issue::NotSquareTooLarge { width: 300, height: 128 })
        );
    }

    #[test]
    fn rejects_corrupt_or_truncated_pngs() {
        let mut bad_signature = png(32, 32, 7);
        bad_signature[1] = b'X';
        assert_eq!(analyze_png(&bad_signature), Err(Issue::InvalidPng));

        let valid = png(32, 32, 8);
        assert_eq!(analyze_png(&valid[..valid.len() - 1]), Err(Issue::InvalidPng));
        assert_eq!(analyze_png(&valid[..20]), Err(Issue::InvalidPng));

        let mut bad_crc = valid.clone();
        let n = bad_crc.len();
        bad_crc[n - 5] ^= 0xFF;
        assert_eq!(analyze_png(&bad_crc), Err(Issue::InvalidPng));

        // Sin IDAT no es una imagen utilizable.
        let mut no_idat = Vec::from(PNG_SIGNATURE);
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&32u32.to_be_bytes());
        ihdr.extend_from_slice(&32u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        no_idat.extend_from_slice(&chunk(b"IHDR", &ihdr));
        no_idat.extend_from_slice(&chunk(b"IEND", &[]));
        assert_eq!(analyze_png(&no_idat), Err(Issue::InvalidPng));
    }

    #[test]
    fn pack_writes_icondir_entries_and_raw_pngs() {
        let png16 = png(16, 16, 0x11);
        let png32 = png(32, 32, 0x22);
        let png256 = png(256, 256, 0x33);
        let images = [
            IconImage { width: 16, height: 16, png: &png16 },
            IconImage { width: 32, height: 32, png: &png32 },
            IconImage { width: 256, height: 256, png: &png256 },
        ];

        let ico = pack_ico(&images).expect("pack ok");
        assert_eq!(u16_at(&ico, 0), 0);
        assert_eq!(u16_at(&ico, 2), 1);
        assert_eq!(u16_at(&ico, 4), 3);

        let dir_end = 6 + 3 * 16;
        let mut expected_offset = dir_end as u32;
        for (i, image) in images.iter().enumerate() {
            let base = 6 + i * 16;
            let expected_dim = [16u8, 32, 0][i];
            assert_eq!(
                (ico[base], ico[base + 1]),
                (expected_dim, expected_dim),
                "dimensiones de la entrada {i}"
            );
            assert_eq!(ico[base + 2], 0); // sin paleta
            assert_eq!(ico[base + 3], 0);
            assert_eq!(u16_at(&ico, base + 4), 1); // planes
            assert_eq!(u16_at(&ico, base + 6), 32); // bpp
            assert_eq!(u32_at(&ico, base + 8) as usize, image.png.len());
            assert_eq!(u32_at(&ico, base + 12), expected_offset);
            let start = expected_offset as usize;
            assert_eq!(&ico[start..start + image.png.len()], image.png);
            expected_offset += image.png.len() as u32;
        }
        assert_eq!(ico.len(), expected_offset as usize);
        assert_eq!(&ico[dir_end..dir_end + 8], &PNG_SIGNATURE);
    }

    #[test]
    fn pack_rejects_invalid_inputs() {
        assert_eq!(pack_ico(&[]), Err(IcoError::NoImages));

        let png16 = png(16, 16, 0x44);
        assert_eq!(
            pack_ico(&[IconImage { width: 16, height: 8, png: &png16 }]),
            Err(IcoError::InvalidImage)
        );
        assert_eq!(
            pack_ico(&[IconImage { width: 512, height: 512, png: &png16 }]),
            Err(IcoError::InvalidImage)
        );
        assert_eq!(
            pack_ico(&[IconImage { width: 16, height: 16, png: b"no es un png" }]),
            Err(IcoError::InvalidImage)
        );
    }
}
