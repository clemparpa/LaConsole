//! Lecture bornée d'un flux de sortie (décision D2.12) : garde le début
//! (20 % du budget) et la fin (80 %), compte les octets coupés au milieu.
//! La mémoire reste bornée par le budget, quelle que soit la taille du flux.

use std::collections::VecDeque;
use std::io::Read;

/// Part du budget gardée pour le début du flux, en pourcentage.
pub const HEAD_PERCENT: usize = 20;

#[derive(Debug)]
pub struct HeadTail {
    head: Vec<u8>,
    head_max: usize,
    tail: VecDeque<u8>,
    tail_max: usize,
    cut: u64,
}

/// Flux capturé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    /// Contenu gardé ; si `cut > 0`, une ligne de mention sépare le début et
    /// la fin.
    pub bytes: Vec<u8>,
    /// Octets coupés au milieu.
    pub cut: u64,
}

impl HeadTail {
    /// Budget total `max` octets : `max * 20 %` pour le début, le reste pour
    /// la fin.
    pub fn new(max: usize) -> Self {
        let head_max = max / 100 * HEAD_PERCENT + max % 100 * HEAD_PERCENT / 100;
        Self {
            head: Vec::new(),
            head_max,
            tail: VecDeque::new(),
            tail_max: max - head_max,
            cut: 0,
        }
    }

    pub fn push(&mut self, mut data: &[u8]) {
        let room = self.head_max - self.head.len();
        if room > 0 {
            let take = room.min(data.len());
            self.head.extend_from_slice(&data[..take]);
            data = &data[take..];
        }
        if data.len() >= self.tail_max {
            self.cut += (self.tail.len() + data.len() - self.tail_max) as u64;
            self.tail.clear();
            self.tail.extend(&data[data.len() - self.tail_max..]);
            return;
        }
        let overflow = (self.tail.len() + data.len()).saturating_sub(self.tail_max);
        self.tail.drain(..overflow);
        self.cut += overflow as u64;
        self.tail.extend(data);
    }

    pub fn finish(self) -> Captured {
        let mut bytes = self.head;
        if self.cut > 0 {
            bytes.extend_from_slice(format!("\n[… {} octets coupés …]\n", self.cut).as_bytes());
        }
        bytes.extend(self.tail);
        Captured {
            bytes,
            cut: self.cut,
        }
    }

    /// Lit `reader` jusqu'à la fin avec un budget de `max` octets.
    pub fn read_all<R: Read>(mut reader: R, max: usize) -> std::io::Result<Captured> {
        let mut capture = Self::new(max);
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => return Ok(capture.finish()),
                Ok(n) => capture.push(&buf[..n]),
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture(chunks: &[&[u8]], max: usize) -> Captured {
        let mut c = HeadTail::new(max);
        for chunk in chunks {
            c.push(chunk);
        }
        c.finish()
    }

    #[test]
    fn small_output_is_kept_whole() {
        let c = capture(&[b"hello ", b"world"], 100);
        assert_eq!(c.bytes, b"hello world");
        assert_eq!(c.cut, 0);
        let exact: Vec<u8> = (0..100u8).collect();
        assert_eq!(capture(&[&exact], 100).bytes, exact);
    }

    #[test]
    fn keeps_twenty_percent_head_and_eighty_percent_tail() {
        let data: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
        for chunk_size in [1, 7, 64, 1000] {
            let chunks: Vec<&[u8]> = data.chunks(chunk_size).collect();
            let c = capture(&chunks, 100);
            assert_eq!(c.cut, 900, "{chunk_size}");
            let marker = b"\n[\xe2\x80\xa6 900 octets coup\xc3\xa9s \xe2\x80\xa6]\n";
            let mut expected = data[..20].to_vec();
            expected.extend_from_slice(marker);
            expected.extend_from_slice(&data[920..]);
            assert_eq!(c.bytes, expected, "{chunk_size}");
        }
    }

    #[test]
    fn budget_split_rounds_down_for_the_head() {
        let c = HeadTail::new(9);
        assert_eq!((c.head_max, c.tail_max), (1, 8));
        let c = HeadTail::new(1024 * 1024);
        assert_eq!(c.head_max + c.tail_max, 1024 * 1024);
        assert_eq!(c.head_max, 1024 * 1024 / 5);
    }

    #[test]
    fn memory_stays_bounded() {
        let mut c = HeadTail::new(1000);
        let chunk = vec![b'x'; 4096];
        for _ in 0..1000 {
            c.push(&chunk);
            assert!(c.head.len() + c.tail.len() <= 1000);
        }
        assert_eq!(c.finish().cut, 4096 * 1000 - 1000);
    }

    #[test]
    fn zero_budget_keeps_nothing() {
        let c = capture(&[b"abc"], 0);
        assert_eq!(c.cut, 3);
        assert!(!c.bytes.contains(&b'a'));
    }

    #[test]
    fn read_all_reads_to_the_end() {
        let data = vec![b'y'; 300_000];
        let c = HeadTail::read_all(&data[..], 1000).unwrap();
        assert_eq!(c.cut, 299_000);
        assert!(c.bytes.ends_with(&[b'y'; 800]));
    }
}
