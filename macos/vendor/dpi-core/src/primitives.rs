use crate::strategy::{decode_hex, PositionPolicy, Primitive, StrategyError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentKind {
    Normal,
    Fake,
    Oob,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub data: Vec<u8>,
    pub kind: SegmentKind,
    pub ttl: Option<u8>,
    /// Stage-4 placeholder. No producer sets this yet; delay order is not
    /// covered by the current fake-socket tests.
    pub delay_ms: u64,
}

impl Segment {
    pub fn normal(data: Vec<u8>) -> Self {
        Self {
            data,
            kind: SegmentKind::Normal,
            ttl: None,
            delay_ms: 0,
        }
    }
}

/// Build the ordered write plan for one ClientHello.
///
/// This is a pure function: the caller decides whether to write the segments,
/// apply TTL, or use TCP OOB. Invalid positions are rejected, not clamped.
pub fn plan(bytes: &[u8], primitives: &[Primitive]) -> Result<Vec<Segment>, StrategyError> {
    plan_with_policy(bytes, primitives, PositionPolicy::Fixed)
}

/// Position is a first-class policy. `Auto`/`Oracle` without a resolved
/// position must return an error, not silently disable desync. Only the
/// explicit `FallbackNoDesync` may produce a no-desync plan.
pub fn plan_with_policy(
    bytes: &[u8],
    primitives: &[Primitive],
    policy: PositionPolicy,
) -> Result<Vec<Segment>, StrategyError> {
    if !policy.may_emit_desync() {
        return Ok(Vec::new());
    }
    if policy != PositionPolicy::Fixed && primitives.iter().any(needs_position) {
        return Err(StrategyError::PositionUnresolved(
            primitives
                .iter()
                .map(Primitive::label)
                .collect::<Vec<_>>()
                .join(","),
        ));
    }
    if primitives.is_empty() {
        return Ok(vec![Segment::normal(bytes.to_vec())]);
    }
    let mut out = Vec::new();
    let mut tail: &[u8] = bytes;
    let mut offset = 0usize;
    for primitive in primitives {
        if let Primitive::SplitN {
            positions,
            jitter_ms,
        } = primitive
        {
            for (index, position) in positions.iter().enumerate() {
                if *position == 0 || *position < offset || *position > offset + tail.len() {
                    return Err(StrategyError::Invalid(format!(
                        "split_n position {position} outside cursor {offset}..{}",
                        offset + tail.len()
                    )));
                }
                let local = *position - offset;
                if local >= tail.len() && index + 1 != positions.len() {
                    return Err(StrategyError::Invalid(format!(
                        "split_n position {position} outside 1..{}",
                        tail.len()
                    )));
                }
                let delay = if *jitter_ms == 0 {
                    0
                } else {
                    (*position as u64 * 7) % (*jitter_ms + 1)
                };
                out.push(Segment {
                    data: tail[..local].to_vec(),
                    kind: SegmentKind::Normal,
                    ttl: None,
                    delay_ms: delay,
                });
                tail = &tail[local..];
                offset += local;
            }
            continue;
        }
        let pos = match primitive {
            Primitive::Split { pos }
            | Primitive::Disorder { pos }
            | Primitive::Oob { pos }
            | Primitive::OobFixed { pos }
            | Primitive::TlsRec { pos } => {
                if *pos == 0 {
                    return Err(StrategyError::Invalid("position 0".into()));
                }
                if *pos < offset {
                    return Err(StrategyError::Invalid(format!(
                        "position {pos} behind cursor {offset}"
                    )));
                }
                *pos - offset
            }
            Primitive::SplitN { .. } | Primitive::Fake { .. } => 0,
        };
        match primitive {
            Primitive::Split { .. } => {
                if pos >= tail.len() {
                    return Err(StrategyError::Invalid(format!(
                        "position {pos} outside 1..{}",
                        tail.len()
                    )));
                }
                out.push(Segment::normal(tail[..pos].to_vec()));
                tail = &tail[pos..];
                offset += pos;
            }
            Primitive::Disorder { .. } => {
                if pos >= tail.len() {
                    return Err(StrategyError::Invalid(format!(
                        "position {pos} outside 1..{}",
                        tail.len()
                    )));
                }
                if pos == 0 {
                    if offset == 0 {
                        return Err(StrategyError::Invalid("disorder position 0".into()));
                    }
                    // ciadpi allows a zero-length disorder at the split point.
                    out.push(Segment::normal(Vec::new()));
                } else if offset > 0 {
                    // In a chained part ciadpi sends the middle slice before
                    // the remaining tail; the reference trace shows
                    // [left, middle, tail], not a swap at this level.
                    out.push(Segment::normal(tail[..pos].to_vec()));
                    tail = &tail[pos..];
                    offset += pos;
                } else {
                    out.push(Segment::normal(tail[pos..].to_vec()));
                    out.push(Segment::normal(tail[..pos].to_vec()));
                    tail = &[];
                }
            }
            Primitive::Oob { .. } | Primitive::OobFixed { .. } => {
                if pos >= tail.len() {
                    return Err(StrategyError::Invalid(format!(
                        "position {pos} outside 1..{}",
                        tail.len()
                    )));
                }
                out.push(Segment::normal(tail[..pos].to_vec()));
                out.push(Segment {
                    data: tail[pos..].to_vec(),
                    kind: SegmentKind::Oob,
                    ttl: None,
                    delay_ms: 0,
                });
                tail = &[];
            }
            Primitive::TlsRec { .. } => {
                if pos >= tail.len() {
                    return Err(StrategyError::Invalid(format!(
                        "position {pos} outside 1..{}",
                        tail.len()
                    )));
                }
                let (first, second) = tls_records(tail, pos)?;
                out.push(Segment::normal(first));
                out.push(Segment::normal(second));
                tail = &[];
            }
            Primitive::SplitN { .. } => unreachable!("handled above"),
            Primitive::Fake {
                ttl,
                payload_hex,
                repeats,
            } => {
                let fake = decode_hex(payload_hex)?;
                for _ in 0..*repeats {
                    out.push(Segment {
                        data: fake.clone(),
                        kind: SegmentKind::Fake,
                        ttl: Some(*ttl),
                        delay_ms: 0,
                    });
                }
            }
        }
    }
    if !tail.is_empty() {
        out.push(Segment::normal(tail.to_vec()));
    }
    Ok(out)
}

/// Resolve `auto`/`oracle` positions from the parsed ClientHello SNI offset.
/// Primitive `pos` is treated as a delta from the SNI host_name for this mode;
/// `fixed` keeps the configured absolute position.
pub fn plan_with_resolved_sni(
    bytes: &[u8],
    primitives: &[Primitive],
    policy: PositionPolicy,
    sni_offset: Option<usize>,
) -> Result<Vec<Segment>, StrategyError> {
    match policy {
        PositionPolicy::Auto | PositionPolicy::Oracle => {
            if !primitives.iter().any(needs_position) {
                return plan_with_policy(bytes, primitives, PositionPolicy::Fixed);
            }
            let base = sni_offset.ok_or_else(|| {
                StrategyError::PositionUnresolved("SNI offset unavailable".into())
            })?;
            let shifted: Vec<Primitive> = primitives
                .iter()
                .map(|p| shift_primitive(p, base))
                .collect();
            plan_with_policy(bytes, &shifted, PositionPolicy::Fixed)
        }
        _ => plan_with_policy(bytes, primitives, policy),
    }
}

fn shift_primitive(primitive: &Primitive, base: usize) -> Primitive {
    match primitive {
        Primitive::Split { pos } => Primitive::Split { pos: base + pos },
        Primitive::Disorder { pos } => Primitive::Disorder { pos: base + pos },
        Primitive::Oob { pos } => Primitive::Oob { pos: base + pos },
        Primitive::OobFixed { .. } => primitive.clone(),
        Primitive::TlsRec { pos } => Primitive::TlsRec { pos: base + pos },
        Primitive::SplitN {
            positions,
            jitter_ms,
        } => Primitive::SplitN {
            positions: positions.iter().map(|p| base + p).collect(),
            jitter_ms: *jitter_ms,
        },
        Primitive::Fake { .. } => primitive.clone(),
    }
}

fn needs_position(primitive: &Primitive) -> bool {
    matches!(
        primitive,
        Primitive::Split { .. }
            | Primitive::Disorder { .. }
            | Primitive::Oob { .. }
            | Primitive::TlsRec { .. }
            | Primitive::SplitN { .. }
    )
}

#[cfg(test)]
mod oob_fixed_tests {
    use super::*;

    #[test]
    fn oob_fixed_stays_absolute_under_auto_policy() {
        let h = crate::tls::build_test_client_hello("x.com");
        let sni = crate::tls::resolve_sni_offset(&h).unwrap().unwrap();
        assert!(sni > 10);
        let plan = plan_with_resolved_sni(
            &h,
            &[Primitive::OobFixed { pos: 3 }],
            PositionPolicy::Auto,
            Some(sni),
        )
        .unwrap();
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].data.len(), 3);
        assert_eq!(plan[1].kind, SegmentKind::Oob);
        assert_eq!(plan[1].data, h[3..]);
    }

    #[test]
    fn oob_fixed_works_without_sni_and_does_not_require_anchor() {
        let h = crate::tls::build_test_client_hello("api.x.com");
        let plan = plan_with_resolved_sni(
            &h,
            &[Primitive::OobFixed { pos: 4 }],
            PositionPolicy::Auto,
            None,
        )
        .unwrap();
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].data.len(), 4);
        assert_eq!(plan[1].kind, SegmentKind::Oob);

        // A genuine relative primitive still requires the SNI anchor.
        let err = plan_with_resolved_sni(
            &h,
            &[Primitive::Oob { pos: 1 }],
            PositionPolicy::Auto,
            None,
        )
        .unwrap_err();
        assert!(matches!(err, StrategyError::PositionUnresolved(_)));
    }
}

fn tls_records(bytes: &[u8], pos: usize) -> Result<(Vec<u8>, Vec<u8>), StrategyError> {
    if bytes.len() < 5 || bytes[0] != 0x16 {
        return Err(StrategyError::Invalid(
            "tlsrec requires a TLS handshake record".into(),
        ));
    }
    let version = [bytes[1], bytes[2]];
    let body = &bytes[5..];
    if pos >= body.len() {
        return Err(StrategyError::Invalid("tlsrec position too large".into()));
    }
    let mut first = Vec::with_capacity(5 + pos);
    first.push(0x16);
    first.extend_from_slice(&version);
    first.extend_from_slice(&(pos as u16).to_be_bytes());
    first.extend_from_slice(&body[..pos]);
    let rest = body.len() - pos;
    let mut second = Vec::with_capacity(5 + rest);
    second.push(0x16);
    second.extend_from_slice(&version);
    second.extend_from_slice(&(rest as u16).to_be_bytes());
    second.extend_from_slice(&body[pos..]);
    Ok((first, second))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello() -> Vec<u8> {
        crate::tls::build_test_client_hello("api.x.com")
    }

    #[test]
    fn split_preserves_bytes_in_order() {
        let h = hello();
        let plan = plan(&h, &[Primitive::Split { pos: 7 }]).unwrap();
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].data, h[..7]);
        assert_eq!(plan[1].data, h[7..]);
    }

    #[test]
    fn disorder_reverses_two_segments() {
        let h = hello();
        let plan = plan(&h, &[Primitive::Disorder { pos: 7 }]).unwrap();
        assert_eq!(plan[0].data, h[7..]);
        assert_eq!(plan[1].data, h[..7]);
    }

    #[test]
    fn tlsrec_builds_two_valid_records() {
        let h = hello();
        let plan = plan(&h, &[Primitive::TlsRec { pos: 10 }]).unwrap();
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].data[0], 0x16);
        assert_eq!(plan[1].data[0], 0x16);
        let mut rebuilt = plan[0].data.clone();
        rebuilt.extend_from_slice(&plan[1].data);
        assert_eq!(rebuilt.len(), h.len() + 5);
    }

    #[test]
    fn oob_splits_and_marks_second_segment() {
        let h = hello();
        let plan = plan(&h, &[Primitive::Oob { pos: 4 }]).unwrap();
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].kind, SegmentKind::Normal);
        assert_eq!(plan[1].kind, SegmentKind::Oob);
        assert_eq!(plan[1].data, h[4..]);
    }

    #[test]
    fn unresolved_position_requires_explicit_fallback() {
        let h = hello();
        let split = [Primitive::Split { pos: 1 }];
        assert!(matches!(
            plan_with_policy(&h, &split, PositionPolicy::Auto),
            Err(StrategyError::PositionUnresolved(_))
        ));
        assert_eq!(
            plan_with_policy(&h, &split, PositionPolicy::FallbackNoDesync).unwrap(),
            Vec::new()
        );
        assert_eq!(
            plan_with_policy(&h, &split, PositionPolicy::Fixed)
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn auto_position_uses_sni_offset() {
        let h = hello();
        let offset = crate::tls::resolve_sni_offset(&h).unwrap().unwrap();
        let plan = plan_with_resolved_sni(
            &h,
            &[Primitive::Split { pos: 3 }],
            PositionPolicy::Auto,
            Some(offset),
        )
        .unwrap();
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].data.len(), offset + 3);
        assert!(plan_with_resolved_sni(
            &h,
            &[Primitive::Split { pos: 3 }],
            PositionPolicy::Auto,
            None
        )
        .is_err());
    }

    #[test]
    fn rejects_zero_and_out_of_range_positions() {
        let h = hello();
        for primitive in [
            Primitive::Split { pos: 0 },
            Primitive::Disorder { pos: 0 },
            Primitive::Oob { pos: 0 },
            Primitive::TlsRec { pos: 0 },
            Primitive::Split { pos: h.len() },
            Primitive::Oob { pos: h.len() },
            Primitive::TlsRec { pos: h.len() },
            Primitive::Split { pos: h.len() + 1 },
        ] {
            assert!(
                plan(&h, std::slice::from_ref(&primitive)).is_err(),
                "should reject {primitive:?}"
            );
        }
    }

    #[test]
    fn split_plus_disorder_matches_ciadpi_zero_segment() {
        let h = hello();
        let offset = crate::tls::resolve_sni_offset(&h).unwrap().unwrap();
        let plan = plan_with_resolved_sni(
            &h,
            &[Primitive::Split { pos: 1 }, Primitive::Disorder { pos: 1 }],
            PositionPolicy::Auto,
            Some(offset),
        )
        .unwrap();
        assert_eq!(plan.len(), 3);
        assert_eq!(plan[0].data.len(), offset + 1);
        assert_eq!(plan[1].data.len(), 0);
        assert_eq!(plan[2].data.len(), h.len() - offset - 1);
        assert_eq!(
            plan.iter().flat_map(|s| s.data.clone()).collect::<Vec<_>>(),
            h
        );
    }

    #[test]
    fn empty_buffer_is_explicit() {
        let empty_plan = plan(&[], &[]).unwrap();
        assert_eq!(empty_plan.len(), 1);
        assert!(empty_plan[0].data.is_empty());
        assert!(plan(&[], &[Primitive::Split { pos: 1 }]).is_err());
    }

    #[test]
    fn fake_ttl_boundaries() {
        for ttl in [1u8, 2, 254, 255] {
            let p = Primitive::Fake {
                ttl,
                payload_hex: "00".into(),
                repeats: 1,
            };
            assert!(p.validate().is_ok(), "ttl {ttl}");
        }
        assert!(Primitive::Fake {
            ttl: 0,
            payload_hex: "00".into(),
            repeats: 1
        }
        .validate()
        .is_err());
        assert!(Primitive::Fake {
            ttl: 1,
            payload_hex: "00".into(),
            repeats: 0
        }
        .validate()
        .is_err());
    }

    #[test]
    fn tlsrec_rejects_non_tls() {
        assert!(plan(b"not tls", &[Primitive::TlsRec { pos: 1 }]).is_err());
    }

    #[test]
    fn fake_precedes_real_and_is_typed() {
        let h = hello();
        let plan = plan(
            &h,
            &[Primitive::Fake {
                ttl: 8,
                payload_hex: "deadbeef".into(),
                repeats: 2,
            }],
        )
        .unwrap();
        assert_eq!(plan.len(), 3);
        assert_eq!(plan[0].kind, SegmentKind::Fake);
        assert_eq!(plan[1].kind, SegmentKind::Fake);
        assert_eq!(plan[2].data, h);
    }
    #[test]
    fn n_fragmentation_produces_n_segments() {
        let h = hello();
        let plan = plan(
            &h,
            &[Primitive::SplitN {
                positions: vec![5, 10, 15],
                jitter_ms: 0,
            }],
        )
        .unwrap();
        assert_eq!(plan.len(), 4);
        let rebuilt: Vec<u8> = plan.iter().flat_map(|s| s.data.clone()).collect();
        assert_eq!(rebuilt, h);
    }

    #[test]
    fn jitter_respects_bounds() {
        let h = hello();
        let plan = plan(
            &h,
            &[Primitive::SplitN {
                positions: vec![5, 10, 15],
                jitter_ms: 7,
            }],
        )
        .unwrap();
        assert!(plan.iter().all(|s| s.delay_ms <= 7));
        assert!(plan.iter().any(|s| s.delay_ms > 0));
    }
}
