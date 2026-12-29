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

#[cfg(test)]
mod tests {
    use super::*;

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
