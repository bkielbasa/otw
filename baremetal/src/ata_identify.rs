//! What a SATA disk says of itself (IDENTIFY DEVICE's 256 words).
//!
//! Pure: tested on the host (tests/baremetal_disk.rs).

use alloc::string::String;
use core::ops::Range;

/// The words of the serial number and of the model.
pub const SERIAL: Range<usize> = 10..20;
pub const MODEL: Range<usize> = 27..47;

fn word(identify: &[u8], index: usize) -> u16 {
    u16::from_le_bytes([identify[index * 2], identify[index * 2 + 1]])
}

/// The text in `words`: two characters a word, the first in its high
/// byte, padded with spaces.
pub fn text(identify: &[u8], words: Range<usize>) -> String {
    let text: String = words.flat_map(|index| word(identify, index).to_be_bytes()).map(char::from).filter(|c| !c.is_control()).collect();
    text.trim().into()
}

/// The bytes of a sector as commands count them: 512, or (word 106 valid
/// and its bit 12 set) twice the 16-bit words of words 117 and 118. A
/// disk with 4096-byte sectors taken for one with 512 would be read and
/// written eight times as far and as much as asked.
pub fn sector_size(identify: &[u8]) -> usize {
    let sizes = word(identify, 106);
    if sizes & 0xC000 == 0x4000 && sizes & 0x1000 != 0 {
        (word(identify, 117) as usize | (word(identify, 118) as usize) << 16) * 2
    } else {
        512
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_with_sectors_of_4096_bytes_says_so() {
        let of = |sizes: u16, words: u32| {
            let mut identify = [0u8; 512];
            identify[212..214].copy_from_slice(&sizes.to_le_bytes());
            identify[234..238].copy_from_slice(&words.to_le_bytes());
            sector_size(&identify)
        };
        assert_eq!(of(0x5000, 2048), 4096);
        // 512 bytes over physical sectors of 4096 (most disks): bit 13.
        assert_eq!(of(0x6003, 0), 512);
        // An old disk: nothing said; and words that are not valid.
        assert_eq!((of(0, 0), of(0x1000, 2048), of(0xFFFF, 2048)), (512, 512, 512));
    }

    /// A disk's answer: `text` in the words from `at`.
    fn with(identify: &mut [u8; 512], words: Range<usize>, text: &str) {
        let mut padded = text.as_bytes().to_vec();
        padded.resize(words.len() * 2, b' ');
        for (index, pair) in words.zip(padded.chunks(2)) {
            identify[index * 2..index * 2 + 2].copy_from_slice(&[pair[1], pair[0]]);
        }
    }

    #[test]
    fn the_model_and_serial_number_are_read_from_swapped_bytes() {
        let mut identify = [0u8; 512];
        with(&mut identify, MODEL, "Example SSD 500GB");
        with(&mut identify, SERIAL, "   S3X4NB0K1");
        assert_eq!((text(&identify, MODEL), text(&identify, SERIAL)), ("Example SSD 500GB".into(), "S3X4NB0K1".into()));
        // One that says nothing.
        assert_eq!(text(&[0; 512], SERIAL), "");
    }
}
