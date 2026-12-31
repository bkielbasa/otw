//! The virtual-terminal sequences a console understands when
//! `ENABLE_VIRTUAL_TERMINAL_PROCESSING` is on: a parser that turns the
//! characters a program writes into printable characters, control
//! characters, and escape sequences (CSI, OSC and plain ESC ones), as the
//! ECMA-48 state machine reads them. What each sequence does to the
//! screen is in `screen`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

const ESC: u16 = 0x1B;
const BEL: u16 = 0x07;

/// What a character written completes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// A character to show.
    Print(u16),
    /// A control character (below 0x20, or DEL).
    Control(u16),
    /// `ESC [ <private> <params> <intermediate> <final>`. A parameter left
    /// out is `None`.
    Csi { private: u8, params: Vec<Option<u32>>, intermediate: u8, last: u8 },
    /// `ESC <intermediate> <final>`.
    Esc { intermediate: u8, last: u8 },
    /// `ESC ] <text> BEL` (or `ESC \`).
    Osc(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Escape,
    EscapeIntermediate,
    Csi,
    Osc,
    /// An ESC inside an OSC string: `\` ends it.
    OscEscape,
}

/// The parser: characters in, actions out.
#[derive(Clone, Debug, Default)]
pub struct Parser {
    state: State,
    private: u8,
    params: Vec<Option<u32>>,
    current: Option<u32>,
    intermediate: u8,
    osc: Vec<u16>,
}

impl Parser {
    /// Whether it is in the middle of a sequence.
    pub fn in_sequence(&self) -> bool {
        self.state != State::Ground
    }

    /// Take one character; what it completes, if anything.
    pub fn feed(&mut self, c: u16) -> Option<Action> {
        match self.state {
            State::Ground => match c {
                ESC => {
                    self.state = State::Escape;
                    self.intermediate = 0;
                    None
                }
                0..=0x1F | 0x7F => Some(Action::Control(c)),
                _ => Some(Action::Print(c)),
            },
            State::Escape => match c {
                0x5B => {
                    self.state = State::Csi;
                    self.private = 0;
                    self.params.clear();
                    self.current = None;
                    self.intermediate = 0;
                    None
                }
                0x5D => {
                    self.state = State::Osc;
                    self.osc.clear();
                    None
                }
                0x20..=0x2F => {
                    self.intermediate = c as u8;
                    self.state = State::EscapeIntermediate;
                    None
                }
                ESC => None,
                0x30..=0x7E => {
                    self.state = State::Ground;
                    Some(Action::Esc { intermediate: 0, last: c as u8 })
                }
                // A control character inside a sequence still does its job.
                0..=0x1F => Some(Action::Control(c)),
                _ => {
                    self.state = State::Ground;
                    None
                }
            },
            State::EscapeIntermediate => match c {
                0x20..=0x2F => None,
                0x30..=0x7E => {
                    self.state = State::Ground;
                    Some(Action::Esc { intermediate: self.intermediate, last: c as u8 })
                }
                _ => {
                    self.state = State::Ground;
                    None
                }
            },
            State::Csi => match c {
                0x30..=0x39 => {
                    let digit = u32::from(c - 0x30);
                    self.current = Some(self.current.unwrap_or(0).saturating_mul(10).saturating_add(digit).min(65535));
                    None
                }
                0x3B | 0x3A => {
                    self.params.push(self.current.take());
                    None
                }
                0x3C..=0x3F => {
                    // `?`, `>`, `<`, `=` before the parameters.
                    if self.params.is_empty() && self.current.is_none() {
                        self.private = c as u8;
                    }
                    None
                }
                0x20..=0x2F => {
                    self.intermediate = c as u8;
                    None
                }
                0x40..=0x7E => {
                    self.state = State::Ground;
                    if self.current.is_some() || !self.params.is_empty() {
                        self.params.push(self.current.take());
                    }
                    Some(Action::Csi {
                        private: self.private,
                        params: std::mem::take(&mut self.params),
                        intermediate: self.intermediate,
                        last: c as u8,
                    })
                }
                ESC => {
                    self.state = State::Escape;
                    None
                }
                0..=0x1F => Some(Action::Control(c)),
                _ => {
                    self.state = State::Ground;
                    None
                }
            },
            State::Osc => match c {
                BEL => {
                    self.state = State::Ground;
                    Some(Action::Osc(String::from_utf16_lossy(&std::mem::take(&mut self.osc))))
                }
                ESC => {
                    self.state = State::OscEscape;
                    None
                }
                _ => {
                    if self.osc.len() < 4096 {
                        self.osc.push(c);
                    }
                    None
                }
            },
            State::OscEscape => {
                self.state = State::Ground;
                let text = String::from_utf16_lossy(&std::mem::take(&mut self.osc));
                if c == b'\\' as u16 {
                    Some(Action::Osc(text))
                } else {
                    // Another sequence begins: the string ends here.
                    self.state = State::Escape;
                    let _ = self.feed(c);
                    Some(Action::Osc(text))
                }
            }
        }
    }
}

/// A parameter, or its default when left out (or 0, for the sequences
/// where 0 means the default).
pub fn param(params: &[Option<u32>], index: usize, default: u32) -> u32 {
    match params.get(index).copied().flatten() {
        Some(0) | None => default,
        Some(value) => value,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn parse(text: &str) -> Vec<Action> {
        let mut parser = Parser::default();
        text.encode_utf16().filter_map(|c| parser.feed(c)).collect()
    }

    #[test]
    fn text_and_controls() {
        assert_eq!(parse("a\r\n"), vec![Action::Print(97), Action::Control(13), Action::Control(10)]);
    }

    #[test]
    fn csi_with_parameters() {
        assert_eq!(
            parse("\x1b[1;31m"),
            vec![Action::Csi { private: 0, params: vec![Some(1), Some(31)], intermediate: 0, last: b'm' }]
        );
        assert_eq!(parse("\x1b[m"), vec![Action::Csi { private: 0, params: vec![], intermediate: 0, last: b'm' }]);
        assert_eq!(
            parse("\x1b[;5H"),
            vec![Action::Csi { private: 0, params: vec![None, Some(5)], intermediate: 0, last: b'H' }]
        );
        assert_eq!(
            parse("\x1b[?25l"),
            vec![Action::Csi { private: b'?', params: vec![Some(25)], intermediate: 0, last: b'l' }]
        );
        assert_eq!(
            parse("\x1b[2 q"),
            vec![Action::Csi { private: 0, params: vec![Some(2)], intermediate: b' ', last: b'q' }]
        );
    }

    #[test]
    fn osc_title_ends_with_bel_or_st() {
        assert_eq!(parse("\x1b]0;Title\x07x"), vec![Action::Osc("0;Title".into()), Action::Print(b'x' as u16)]);
        assert_eq!(parse("\x1b]2;T\x1b\\"), vec![Action::Osc("2;T".into())]);
    }

    #[test]
    fn plain_escapes() {
        assert_eq!(parse("\x1b7\x1b8"), vec![Action::Esc { intermediate: 0, last: b'7' }, Action::Esc { intermediate: 0, last: b'8' }]);
        assert_eq!(parse("\x1b(Bz"), vec![Action::Esc { intermediate: b'(', last: b'B' }, Action::Print(b'z' as u16)]);
    }

    #[test]
    fn defaults_for_missing_parameters() {
        assert_eq!(param(&[], 0, 1), 1);
        assert_eq!(param(&[Some(0)], 0, 1), 1);
        assert_eq!(param(&[None, Some(7)], 1, 1), 7);
    }

    #[test]
    fn sequences_split_across_writes() {
        let mut parser = Parser::default();
        let mut out = Vec::new();
        for part in ["\x1b", "[3", "2m", "ok"] {
            out.extend(part.encode_utf16().filter_map(|c| parser.feed(c)));
        }
        assert_eq!(out[0], Action::Csi { private: 0, params: vec![Some(32)], intermediate: 0, last: b'm' });
        assert_eq!(out.len(), 3);
    }
}
