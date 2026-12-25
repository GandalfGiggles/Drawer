//! Tiles packed small, for files and for older undo steps.

use std::fmt;

use crate::tile::{TILE, TilePixels};

const BYTES: usize = TILE * TILE * 4;

/// Packed bytes that are not a tile, such as in a damaged file.
#[derive(Debug, PartialEq, Eq)]
pub struct BadTile;

impl fmt::Display for BadTile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a part of the picture is damaged")
    }
}

impl std::error::Error for BadTile {}

/// LZ4 over the pixels, row by row, lowest byte first. Files depend on this: never change it,
/// add another way beside it.
pub fn pack(pixels: &TilePixels) -> Vec<u8> {
    if cfg!(target_endian = "little") {
        lz4_flex::block::compress(bytemuck::cast_slice(pixels))
    } else {
        let bytes: Vec<u8> = pixels.iter().flat_map(|pixel| pixel.to_le_bytes()).collect();
        lz4_flex::block::compress(&bytes)
    }
}

pub fn unpack(packed: &[u8]) -> Result<Box<TilePixels>, BadTile> {
    let space = vec![0u32; TILE * TILE].into_boxed_slice();
    let mut pixels: Box<TilePixels> = space.try_into().expect("as long as a tile");
    let bytes: &mut [u8] = bytemuck::cast_slice_mut(&mut pixels[..]);
    match lz4_flex::block::decompress_into(packed, bytes) {
        Ok(BYTES) => {}
        _ => return Err(BadTile),
    }
    for pixel in pixels.iter_mut() {
        *pixel = u32::from_le(*pixel);
    }
    Ok(pixels)
}

/// A tile of a selection, only for undo. It is in no file.
pub(crate) fn pack_cover(pixels: &[u8]) -> Box<[u8]> {
    lz4_flex::block::compress(pixels).into()
}

pub(crate) fn unpack_cover(packed: &[u8]) -> Option<Vec<u8>> {
    lz4_flex::block::decompress(packed, TILE * TILE).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacked_is_the_same_again() {
        let mut pixels = [0u32; TILE * TILE];
        for (i, pixel) in pixels.iter_mut().enumerate() {
            *pixel = (i as u32).wrapping_mul(2_654_435_761) >> (i % 32);
        }
        assert_eq!(*unpack(&pack(&pixels)).unwrap(), pixels);
        let empty = pack(&[0; TILE * TILE]);
        assert!(empty.len() < 400, "{}", empty.len());
    }

    #[test]
    fn damage_is_noticed() {
        let packed = pack(&[7; TILE * TILE]);
        assert_eq!(unpack(&packed[..packed.len() - 3]), Err(BadTile));
        assert_eq!(unpack(&[]), Err(BadTile));
        assert_eq!(unpack(&[255; 100]), Err(BadTile));
        // A packed tile that would be too big.
        let big = lz4_flex::block::compress(&vec![1u8; BYTES + 4]);
        assert_eq!(unpack(&big), Err(BadTile));
    }
}
