//! Trusted owner-lane byte framing only; lease validates UTF-8.
//! Caller retains unread chunk tails, pairs frame with descriptor and physical ticket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    NeedInput,
    Record,
    Eof,
    Quota,
    Busy,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub status: Status,
    pub consumed: usize,
}

pub struct StdinByteFramer {
    buffer: Box<[u8]>,
    used: usize,
    length: usize,
    ready: bool,
    ended: bool,
    failed: bool,
}
impl StdinByteFramer {
    pub fn new(limit: usize) -> Result<Self, Status> {
        if !(1..=65536).contains(&limit) {
            return Err(Status::Quota);
        }
        Ok(Self {
            buffer: vec![0; limit + 1].into_boxed_slice(),
            used: 0,
            length: 0,
            ready: false,
            ended: false,
            failed: false,
        })
    }
    fn clear(&mut self) {
        self.buffer[..self.used].fill(0);
        self.used = 0;
        self.length = 0;
        self.ready = false;
    }
    fn quota(&mut self) -> Status {
        self.clear();
        self.failed = true;
        Status::Quota
    }
    /// Consume at most one record, retaining no reference to the input.
    pub fn feed(&mut self, input: &[u8]) -> Step {
        if self.failed {
            return Step {
                status: Status::Quota,
                consumed: 0,
            };
        }
        if self.ready {
            return Step {
                status: Status::Busy,
                consumed: 0,
            };
        }
        if self.ended {
            return Step {
                status: Status::Eof,
                consumed: 0,
            };
        }
        let limit = self.buffer.len() - 1;
        for (i, &byte) in input.iter().enumerate() {
            if byte == b'\n' {
                self.length =
                    self.used - usize::from(self.used > 0 && self.buffer[self.used - 1] == b'\r');
                self.ready = true;
                return Step {
                    status: Status::Record,
                    consumed: i + 1,
                };
            }
            if self.used == self.buffer.len() || (self.used == limit && byte != b'\r') {
                return Step {
                    status: self.quota(),
                    consumed: i + 1,
                };
            }
            self.buffer[self.used] = byte;
            self.used += 1;
        }
        Step {
            status: Status::NeedInput,
            consumed: input.len(),
        }
    }
    pub fn finish(&mut self) -> Status {
        if self.failed {
            return Status::Quota;
        }
        if self.ready {
            return Status::Busy;
        }
        if self.ended {
            return Status::Eof;
        }
        self.ended = true;
        if self.used == 0 {
            return Status::Eof;
        }
        if self.used == self.buffer.len() {
            return self.quota();
        }
        self.length = self.used;
        self.ready = true;
        Status::Record
    }
    pub fn record(&self) -> Option<&[u8]> {
        self.ready.then_some(&self.buffer[..self.length])
    }
    pub fn acknowledge(&mut self) -> bool {
        if !self.ready {
            return false;
        }
        self.clear();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Status::*;
    type Output = (Vec<Vec<u8>>, Status);
    fn oracle(input: &[u8], limit: usize) -> Output {
        let mut out = Vec::new();
        let mut start = 0;
        for i in 0..=input.len() {
            let lf = i < input.len() && input[i] == b'\n';
            if !lf && i != input.len() {
                continue;
            }
            if !lf && i == start {
                break;
            }
            let end = i - usize::from(lf && i > start && input[i - 1] == b'\r');
            if end - start > limit {
                return (out, Quota);
            }
            out.push(input[start..end].to_vec());
            start = i + 1;
        }
        (out, Eof)
    }
    fn accept(f: &mut StdinByteFramer, out: &mut Vec<Vec<u8>>) {
        out.push(f.record().unwrap().to_vec());
        assert_eq!(
            f.feed(b"ignored"),
            Step {
                status: Busy,
                consumed: 0
            }
        );
        assert_eq!(f.finish(), Busy);
        assert!(f.acknowledge() && !f.acknowledge());
        assert_eq!(f.record(), None);
    }
    fn chunk(f: &mut StdinByteFramer, out: &mut Vec<Vec<u8>>, mut input: &[u8]) -> Status {
        while !input.is_empty() {
            let step = f.feed(input);
            assert!(step.consumed > 0 && step.consumed <= input.len());
            input = &input[step.consumed..];
            match step.status {
                Quota => return Quota,
                Record => accept(f, out),
                NeedInput => assert!(input.is_empty()),
                _ => panic!("unexpected step"),
            }
        }
        NeedInput
    }
    fn run(input: &[u8], limit: usize, mask: usize) -> Output {
        let mut f = StdinByteFramer::new(limit).unwrap();
        let mut out = Vec::new();
        assert_eq!(f.feed(b"").status, NeedInput);
        let mut start = 0;
        for end in 1..=input.len() {
            if end != input.len() && mask & (1 << (end - 1)) == 0 {
                continue;
            }
            if chunk(&mut f, &mut out, &input[start..end]) == Quota {
                assert_eq!(f.finish(), Quota);
                assert_eq!(
                    f.feed(b"\n"),
                    Step {
                        status: Quota,
                        consumed: 0
                    }
                );
                return (out, Quota);
            }
            start = end;
        }
        let mut end = f.finish();
        if end == Record {
            accept(&mut f, &mut out);
            end = f.finish();
        }
        assert!(matches!(end, Eof | Quota));
        assert_eq!(f.finish(), end);
        assert_eq!(
            f.feed(b"x"),
            Step {
                status: end,
                consumed: 0
            }
        );
        (out, end)
    }
    fn walk(bytes: &mut Vec<u8>, remaining: usize, cases: &mut usize) {
        for limit in 1..=3 {
            let expected = oracle(bytes, limit);
            for mask in 0..(1 << bytes.len().saturating_sub(1)) {
                assert_eq!(run(bytes, limit, mask), expected);
                *cases += 1;
            }
        }
        if remaining != 0 {
            for byte in [0, 10, 13, 65, 194, 162, 255] {
                bytes.push(byte);
                walk(bytes, remaining - 1, cases);
                bytes.pop();
            }
        }
    }
    #[test]
    fn exhaustive_partitions_and_bounds() {
        let mut cases = 0;
        walk(&mut Vec::new(), 4, &mut cases);
        assert_eq!(cases, 62058);
        assert!(StdinByteFramer::new(0).is_err() && StdinByteFramer::new(65537).is_err());
        let mut f = StdinByteFramer::new(65536).unwrap();
        let mut large = vec![b'a'; 65536];
        large.extend_from_slice(b"\r\n");
        assert_eq!(
            f.feed(&large),
            Step {
                status: Record,
                consumed: 65538
            }
        );
        assert_eq!(f.record().unwrap().len(), 65536);
        assert!(f.acknowledge());
        assert_eq!(f.finish(), Eof);
        println!("PASS {cases} bounded byte framing cases");
    }
    #[cfg(unix)]
    #[test]
    fn actual_os_pipe() {
        use std::io::Read;
        use std::process::{Command, Stdio};
        let mut child = Command::new("sh")
            .args(["-c", "printf '\\360\\237\\230\\200\\r\\n\\nx\\r'"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdout.take().unwrap();
        let mut f = StdinByteFramer::new(8).unwrap();
        let mut out = Vec::new();
        let mut buf = [0; 2];
        loop {
            let n = pipe.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            assert_eq!(chunk(&mut f, &mut out, &buf[..n]), NeedInput);
        }
        assert!(child.wait().unwrap().success());
        assert_eq!(f.finish(), Record);
        accept(&mut f, &mut out);
        assert_eq!(f.finish(), Eof);
        assert_eq!(out, vec!["😀".as_bytes().to_vec(), vec![], b"x\r".to_vec()]);
    }
}
