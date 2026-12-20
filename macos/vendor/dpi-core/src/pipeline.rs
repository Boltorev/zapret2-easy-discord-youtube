//! accept -> strategy -> plan -> writer for the first ClientHello.
//!
//! `server::serve` calls this after the SOCKS5 accept and target connect; the
//! Android writer implements `SegmentSink`. The function name for the auto
//! resolver path is `write_first_flight`.

use crate::primitives::plan_with_resolved_sni;
use crate::strategy::Strategy;
use crate::tls::parse_client_hello;
use crate::writer::{write_segments, SegmentSink};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PipelineError {
    #[error("TLS: {0}")]
    Tls(#[from] crate::tls::ParseError),
    #[error("strategy: {0}")]
    Strategy(#[from] crate::strategy::StrategyError),
    #[error("write: {0}")]
    Io(#[from] std::io::Error),
}

/// Plan the first flight. Non-TLS is a split cancel (one unchanged segment).
pub fn plan_first_flight(
    hello_bytes: &[u8],
    strategy: &Strategy,
    host: &str,
) -> Result<Vec<crate::primitives::Segment>, PipelineError> {
    let hello = match parse_client_hello(hello_bytes) {
        Ok(h) => h,
        Err(crate::tls::ParseError::NotTls) => {
            return Ok(vec![crate::primitives::Segment::normal(
                hello_bytes.to_vec(),
            )]);
        }
        Err(e) => return Err(PipelineError::Tls(e)),
    };
    // ciadpi chooses -H by the SNI parsed from ClientHello, even when the
    // CONNECT target is a bare IP or a different domain.
    let effective_host = hello.sni.as_deref().unwrap_or(host);
    let primitives = strategy.for_host(effective_host);
    Ok(plan_with_resolved_sni(
        hello_bytes,
        primitives,
        strategy.position_policy,
        hello.sni_offset,
    )?)
}

/// The auto path: parse ClientHello -> resolve SNI offset -> host strategy ->
/// plan with anchor `+s` -> write via the sink. Returns segment count.
pub fn write_first_flight<S: SegmentSink>(
    hello_bytes: &[u8],
    strategy: &Strategy,
    host: &str,
    sink: &mut S,
) -> Result<usize, PipelineError> {
    let plan = plan_first_flight(hello_bytes, strategy, host)?;
    write_segments(sink, &plan)?;
    Ok(plan.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::SegmentKind;
    use crate::strategy::{Primitive, Strategy};
    use indexmap::IndexMap;
    use std::io;

    struct Sink {
        kinds: Vec<(SegmentKind, usize)>,
        written: Vec<u8>,
    }
    impl SegmentSink for Sink {
        fn write_segment(&mut self, data: &[u8], _oob: bool) -> io::Result<()> {
            self.kinds.push((SegmentKind::Normal, data.len()));
            self.written.extend_from_slice(data);
            Ok(())
        }
        fn set_ttl(&mut self, _ttl: u8) -> io::Result<()> {
            Ok(())
        }
        fn delay(&mut self, _millis: u64) {}
    }

    #[test]
    fn non_tls_is_split_cancel_unchanged() {
        let bytes = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";
        let strategy = auto_strategy("pbs.twimg.com");
        let mut sink = Sink {
            kinds: Vec::new(),
            written: Vec::new(),
        };
        let n = write_first_flight(bytes, &strategy, "x", &mut sink).unwrap();
        assert_eq!(n, 1);
        assert_eq!(sink.written, bytes);
    }

    #[test]
    fn connect_ip_uses_sni_for_host_rule() {
        let hello = crate::tls::build_test_client_hello("pbs.twimg.com");
        let strategy = auto_strategy("pbs.twimg.com");
        let mut sink = Sink {
            kinds: Vec::new(),
            written: Vec::new(),
        };
        let n = write_first_flight(&hello, &strategy, "203.0.113.7", &mut sink).unwrap();
        assert_eq!(n, 2);
        let offset = crate::tls::resolve_sni_offset(&hello).unwrap().unwrap();
        assert_eq!(sink.kinds[0].1, offset + 3);
    }

    #[test]
    fn connect_domain_mismatch_uses_sni() {
        let hello = crate::tls::build_test_client_hello("pbs.twimg.com");
        let strategy = auto_strategy("pbs.twimg.com");
        let mut sink = Sink {
            kinds: Vec::new(),
            written: Vec::new(),
        };
        let n = write_first_flight(&hello, &strategy, "wrong.example", &mut sink).unwrap();
        assert_eq!(n, 2);
        let offset = crate::tls::resolve_sni_offset(&hello).unwrap().unwrap();
        assert_eq!(sink.kinds[0].1, offset + 3);
    }

    fn auto_strategy(host: &str) -> Strategy {
        let mut hosts = IndexMap::new();
        hosts.insert(
            host.to_string(),
            crate::strategy::HostRule {
                primitives: vec![Primitive::Oob { pos: 3 }],
            },
        );
        Strategy {
            schema: 1,
            name: "auto".into(),
            default: vec![],
            position_policy: crate::strategy::PositionPolicy::Auto,
            hosts,
        }
    }

    #[test]
    fn auto_pbs_anchor_writes_from_sni() {
        let hello = crate::tls::build_test_client_hello("pbs.twimg.com");
        let mut hosts = IndexMap::new();
        hosts.insert(
            "pbs.twimg.com".to_string(),
            crate::strategy::HostRule {
                primitives: vec![Primitive::Oob { pos: 3 }],
            },
        );
        let strategy = Strategy {
            schema: 1,
            name: "auto".into(),
            default: vec![],
            position_policy: crate::strategy::PositionPolicy::Auto,
            hosts,
        };
        let mut sink = Sink {
            kinds: Vec::new(),
            written: Vec::new(),
        };
        let segments = write_first_flight(&hello, &strategy, "pbs.twimg.com", &mut sink).unwrap();
        assert_eq!(segments, 2);
        let offset = crate::tls::resolve_sni_offset(&hello).unwrap().unwrap();
        assert_eq!(sink.kinds[0].1, offset + 3);
    }
}
