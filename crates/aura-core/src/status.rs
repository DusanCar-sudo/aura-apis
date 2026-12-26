//! Incremental OSC parsing. Only complete, bounded OSC 7501 sequences update state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Working,
    Blocked,
    Done,
    Idle,
    #[default]
    Unknown,
}

pub struct Parser {
    state: Scan,
    payload: Vec<u8>,
    pub status: Status,
}

#[derive(Default)]
enum Scan {
    #[default]
    Ground,
    Escape,
    Osc,
    OscEscape,
    Discard,
    DiscardEscape,
}

impl Default for Parser {
    fn default() -> Self {
        Self {
            state: Scan::Ground,
            payload: Vec::new(),
            status: Status::Unknown,
        }
    }
}

impl Parser {
    pub fn feed(&mut self, bytes: &[u8]) {
        use Scan::*;
        for &byte in bytes {
            self.state = match (&self.state, byte) {
                (Ground | Escape, 27) => Escape,
                (Escape, b']') => {
                    self.payload.clear();
                    Osc
                }
                (Osc, 7) | (OscEscape, b'\\') => {
                    if let Some(value) = self.payload.strip_prefix(b"7501;") {
                        let token = value.strip_prefix(b"status=").unwrap_or(value);
                        self.status = match token {
                            b"working" => Status::Working,
                            b"blocked" => Status::Blocked,
                            b"done" => Status::Done,
                            b"idle" => Status::Idle,
                            _ => Status::Unknown,
                        };
                    }
                    Ground
                }
                (Osc, 27) => OscEscape,
                (Osc, _) if self.payload.len() < 1024 => {
                    self.payload.push(byte);
                    Osc
                }
                (Discard, 7) | (DiscardEscape, b'\\') => Ground,
                (Discard | OscEscape, 27) => DiscardEscape,
                (Osc | OscEscape | Discard | DiscardEscape, _) => Discard,
                _ => Ground,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragmented_status_and_unrelated_osc() {
        let mut parser = Parser::default();
        parser.feed(b"\x1b]750");
        parser.feed(b"1;working\x1b");
        assert_eq!(parser.status, Status::Unknown);
        parser.feed(b"\\\x1b]0;blocked\x07");
        assert_eq!(parser.status, Status::Working);
        parser.feed(b"\x1b]7501;status=blocked\x07");
        assert_eq!(parser.status, Status::Blocked);
        parser.feed(b"\x1b]7501;done\x07");
        assert_eq!(parser.status, Status::Done);
        parser.feed(b"\x1b]7501;idle\x07");
        assert_eq!(parser.status, Status::Idle);
    }

    #[test]
    fn unknown_and_oversized_osc_do_not_panic_or_corrupt() {
        let mut parser = Parser::default();
        parser.feed(b"\x1b]7501;working\x07");
        assert_eq!(parser.status, Status::Working);
        parser.feed(b"\x1b]7501;status=nonsense\x07");
        assert_eq!(parser.status, Status::Unknown);
        let mut oversized = Vec::from(b"\x1b]7501;".as_slice());
        oversized.extend(std::iter::repeat_n(b'a', 2048));
        oversized.push(7);
        parser.feed(&oversized);
        // Oversized payload is discarded cleanly, leaving prior state untouched.
        assert_eq!(parser.status, Status::Unknown);
    }
}
