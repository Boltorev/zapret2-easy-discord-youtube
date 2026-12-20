//! Write-backend contract for a primitive plan.
//!
//! Android Stage 2 implements `SegmentSink` over a protected TCP socket:
//! writes, IP_TTL sockopt, MSG_OOB and delays. The fake sink in tests
//! freezes the expected order before the JNI layer exists.

use crate::primitives::{Segment, SegmentKind};
use std::io;

pub const DEFAULT_TTL: u8 = 64;

pub trait SegmentSink {
    fn write_segment(&mut self, data: &[u8], oob: bool) -> io::Result<()>;
    fn set_ttl(&mut self, ttl: u8) -> io::Result<()>;
    fn delay(&mut self, millis: u64);
}

/// Transport used by the live first-flight path. `send(..., oob=true)` must
/// map to TCP `MSG_OOB`, not to a normal `write`.
pub trait RawTransport {
    fn send(&mut self, data: &[u8], oob: bool) -> io::Result<()>;
    fn set_ttl(&mut self, ttl: u8) -> io::Result<()>;
    fn delay(&mut self, _millis: u64) {}

    /// ciadpi send_oob(): prefix + OOB char in one MSG_OOB call. The normal
    /// suffix is written separately by `write_raw_segments`.
    fn send_oob_urgent(&mut self, prefix: &[u8]) -> io::Result<()> {
        if !prefix.is_empty() {
            self.send(prefix, false)?;
        }
        self.send(b"a", true)
    }
}

pub fn write_raw_segments<T: RawTransport>(
    transport: &mut T,
    segments: &[Segment],
) -> io::Result<()> {
    let mut pending: Option<&Segment> = None;
    let mut index = 0usize;
    while index < segments.len() {
        let segment = &segments[index];
        if segment.kind == SegmentKind::Oob {
            // The OOB byte is an extra 'a' sent via MSG_OOB; the suffix still
            // contains the original split byte and is sent as normal data.
            let prefix = pending.take();
            let prefix_data = prefix.map(|s| s.data.as_slice()).unwrap_or(&[]);
            let prefix_ttl = prefix.and_then(|s| s.ttl);
            if let Some(ttl) = prefix_ttl {
                transport.set_ttl(ttl)?;
            }
            if let Some(p) = prefix {
                if p.delay_ms > 0 {
                    transport.delay(p.delay_ms);
                }
            }
            let result = transport.send_oob_urgent(prefix_data);
            if let Err(error) = result {
                if prefix_ttl.is_some() {
                    let _ = transport.set_ttl(DEFAULT_TTL);
                }
                return Err(error);
            }
            if prefix_ttl.is_some() {
                transport.set_ttl(DEFAULT_TTL)?;
            }
            let old_ttl = segment.ttl;
            if let Some(ttl) = old_ttl {
                transport.set_ttl(ttl)?;
            }
            if segment.delay_ms > 0 {
                transport.delay(segment.delay_ms);
            }
            let result = transport.send(&segment.data, false);
            if let Err(error) = result {
                if old_ttl.is_some() {
                    let _ = transport.set_ttl(DEFAULT_TTL);
                }
                return Err(error);
            }
            if old_ttl.is_some() {
                transport.set_ttl(DEFAULT_TTL)?;
            }
            index += 1;
            continue;
        }
        if index + 1 < segments.len() && segments[index + 1].kind == SegmentKind::Oob {
            pending = Some(segment);
            index += 1;
            continue;
        }
        let old_ttl = segment.ttl;
        if let Some(ttl) = old_ttl {
            transport.set_ttl(ttl)?;
        }
        if segment.delay_ms > 0 {
            transport.delay(segment.delay_ms);
        }
        let result = transport.send(&segment.data, false);
        if let Err(error) = result {
            if old_ttl.is_some() {
                let _ = transport.set_ttl(DEFAULT_TTL);
            }
            return Err(error);
        }
        if old_ttl.is_some() {
            transport.set_ttl(DEFAULT_TTL)?;
        }
        index += 1;
    }
    Ok(())
}

pub fn write_segments<S: SegmentSink>(sink: &mut S, segments: &[Segment]) -> io::Result<()> {
    for segment in segments {
        let old_ttl = segment.ttl;
        if let Some(ttl) = old_ttl {
            sink.set_ttl(ttl)?;
        }
        if segment.delay_ms > 0 {
            sink.delay(segment.delay_ms);
        }
        let oob = segment.kind == SegmentKind::Oob;
        if let Err(error) = sink.write_segment(&segment.data, oob) {
            // Never leave the socket with a fake TTL after a failed write.
            if old_ttl.is_some() {
                let _ = sink.set_ttl(DEFAULT_TTL);
            }
            return Err(error);
        }
        if old_ttl.is_some() {
            sink.set_ttl(DEFAULT_TTL)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::plan;
    use crate::strategy::Primitive;

    #[derive(Debug, PartialEq, Eq)]
    enum Event {
        Write(Vec<u8>, bool),
        Ttl(u8),
        Delay(u64),
    }

    #[derive(Default)]
    struct FakeSink {
        events: Vec<Event>,
    }

    impl SegmentSink for FakeSink {
        fn write_segment(&mut self, data: &[u8], oob: bool) -> io::Result<()> {
            self.events.push(Event::Write(data.to_vec(), oob));
            Ok(())
        }
        fn set_ttl(&mut self, ttl: u8) -> io::Result<()> {
            self.events.push(Event::Ttl(ttl));
            Ok(())
        }
        fn delay(&mut self, millis: u64) {
            self.events.push(Event::Delay(millis));
        }
    }

    #[test]
    fn fake_sets_ttl_writes_and_restores() {
        let hello = b"\x16\x03\x01\x00\x02hi";
        let segments = plan(
            hello,
            &[Primitive::Fake {
                ttl: 3,
                payload_hex: "dead".into(),
                repeats: 1,
            }],
        )
        .unwrap();
        let mut sink = FakeSink::default();
        write_segments(&mut sink, &segments).unwrap();
        assert_eq!(
            sink.events,
            vec![
                Event::Ttl(3),
                Event::Write(vec![0xde, 0xad], false),
                Event::Ttl(DEFAULT_TTL),
                Event::Write(hello.to_vec(), false),
            ]
        );
    }

    #[test]
    fn raw_transport_oob_flag_is_real() {
        struct Fake {
            flags: Vec<bool>,
        }
        impl RawTransport for Fake {
            fn send(&mut self, _data: &[u8], oob: bool) -> io::Result<()> {
                self.flags.push(oob);
                Ok(())
            }
            fn set_ttl(&mut self, _ttl: u8) -> io::Result<()> {
                Ok(())
            }
        }
        let hello = b"\x16\x03\x01\x00\x02hi";
        let segments = plan(hello, &[Primitive::Oob { pos: 3 }]).unwrap();
        let mut f = Fake { flags: Vec::new() };
        write_raw_segments(&mut f, &segments).unwrap();
        assert_eq!(f.flags, vec![false, true, false]);
    }

    #[test]
    fn oob_is_set_only_on_second_segment() {
        let hello = b"\x16\x03\x01\x00\x02hi";
        let segments = plan(hello, &[Primitive::Oob { pos: 3 }]).unwrap();
        let mut sink = FakeSink::default();
        write_segments(&mut sink, &segments).unwrap();
        assert_eq!(sink.events[0], Event::Write(hello[..3].to_vec(), false));
        assert_eq!(sink.events[1], Event::Write(hello[3..].to_vec(), true));
    }

    #[test]
    fn fake_write_error_restores_ttl() {
        struct FailingSink {
            events: Vec<Event>,
        }
        impl SegmentSink for FailingSink {
            fn write_segment(&mut self, data: &[u8], oob: bool) -> io::Result<()> {
                self.events.push(Event::Write(data.to_vec(), oob));
                Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "fake write failed",
                ))
            }
            fn set_ttl(&mut self, ttl: u8) -> io::Result<()> {
                self.events.push(Event::Ttl(ttl));
                Ok(())
            }
            fn delay(&mut self, millis: u64) {
                self.events.push(Event::Delay(millis));
            }
        }
        let hello = b"\x16\x03\x01\x00\x02hi";
        let segments = plan(
            hello,
            &[Primitive::Fake {
                ttl: 3,
                payload_hex: "dead".into(),
                repeats: 1,
            }],
        )
        .unwrap();
        let mut sink = FailingSink { events: Vec::new() };
        let err = write_segments(&mut sink, &segments).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(sink.events[0], Event::Ttl(3));
        assert_eq!(sink.events[1], Event::Write(vec![0xde, 0xad], false));
        assert_eq!(sink.events[2], Event::Ttl(DEFAULT_TTL));
    }

    #[test]
    fn split_writes_in_plan_order() {
        let hello = b"abcdef";
        let segments = plan(hello, &[Primitive::Split { pos: 2 }]).unwrap();
        let mut sink = FakeSink::default();
        write_segments(&mut sink, &segments).unwrap();
        assert_eq!(
            sink.events,
            vec![
                Event::Write(b"ab".to_vec(), false),
                Event::Write(b"cdef".to_vec(), false)
            ]
        );
    }
}
