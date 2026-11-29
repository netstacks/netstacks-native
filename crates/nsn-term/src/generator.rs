//! Deterministic device-like output for examples and throughput tests.

use std::io::Write as _;

/// Deterministic coloured output resembling interface counters and a large `cat`.
#[derive(Clone, Debug, Default)]
pub struct OutputGenerator {
    line_no: u64,
}

impl OutputGenerator {
    /// Start generating from the first line.
    #[must_use]
    pub const fn new() -> Self {
        Self { line_no: 0 }
    }

    /// Produce at least `bytes` bytes, ending on a whole CRLF-terminated line.
    #[must_use]
    pub fn chunk(&mut self, bytes: usize) -> Vec<u8> {
        let mut output = Vec::with_capacity(bytes.saturating_add(192));
        while output.len() < bytes {
            let number = self.line_no;
            self.line_no = self.line_no.wrapping_add(1);
            let colour = 31 + (number % 7);
            let interface = number % 48;
            let octets = number.wrapping_mul(7919) % 1_000_000_007;
            let packet_colour = (number % 6) + 1;
            let packets = number.wrapping_mul(104_729) % 99_991;
            let _ = write!(
                output,
                "\x1b[{colour}m{number:08}\x1b[0m GigabitEthernet0/0/{interface}  up  up  \x1b[1m{octets}\x1b[0m in \x1b[3{packet_colour}m{packets}\x1b[0m pkts  mtu 1500  bw 1000000 Kbit/sec  dly 10 usec\r\n",
            );
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_have_requested_size_and_whole_lines() {
        let mut generator = OutputGenerator::new();
        let first = generator.chunk(4096);
        let second = generator.chunk(1);
        assert!(first.len() >= 4096);
        assert!(first.ends_with(b"\r\n"));
        assert!(second.ends_with(b"\r\n"));
        assert_ne!(first[0..16], second[0..16]);
    }
}
