use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum StrategyError {
    #[error("read {path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("parse {path}: {source}")]
    Parse {
        path: String,
        source: toml::de::Error,
    },
    #[error("invalid strategy: {0}")]
    Invalid(String),
    #[error("position unresolved for {0}; explicit fallback required")]
    PositionUnresolved(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PositionPolicy {
    #[default]
    Fixed,
    Auto,
    Oracle,
    /// Explicitly allow no-desync when no position can be resolved.
    FallbackNoDesync,
}

impl PositionPolicy {
    pub fn may_emit_desync(self) -> bool {
        matches!(
            self,
            PositionPolicy::Fixed | PositionPolicy::Auto | PositionPolicy::Oracle
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Primitive {
    Split {
        pos: usize,
    },
    Disorder {
        pos: usize,
    },
    Oob {
        pos: usize,
    },
    /// OOB split at an absolute byte position, even under Auto/Oracle policy.
    OobFixed {
        pos: usize,
    },
    Fake {
        ttl: u8,
        payload_hex: String,
        #[serde(default = "default_repeats")]
        repeats: u8,
    },
    #[serde(rename = "tlsrec")]
    TlsRec {
        pos: usize,
    },
    /// Fragmentation into N segments at absolute/SNI-relative positions.
    #[serde(rename = "split_n")]
    SplitN {
        positions: Vec<usize>,
        #[serde(default)]
        jitter_ms: u64,
    },
}

fn default_repeats() -> u8 {
    1
}

impl Primitive {
    pub fn label(&self) -> &'static str {
        match self {
            Primitive::Split { .. } => "split",
            Primitive::Disorder { .. } => "disorder",
            Primitive::Oob { .. } => "oob",
            Primitive::OobFixed { .. } => "oob_fixed",
            Primitive::Fake { .. } => "fake",
            Primitive::TlsRec { .. } => "tlsrec",
            Primitive::SplitN { .. } => "split_n",
        }
    }

    pub fn validate(&self) -> Result<(), StrategyError> {
        match self {
            Primitive::Split { pos }
            | Primitive::Disorder { pos }
            | Primitive::Oob { pos }
            | Primitive::OobFixed { pos }
            | Primitive::TlsRec { pos } => {
                if *pos == 0 {
                    return Err(StrategyError::Invalid(format!(
                        "{} position must be > 0",
                        self.label()
                    )));
                }
            }
            Primitive::SplitN {
                positions,
                jitter_ms,
            } => {
                if positions.is_empty() || positions[0] == 0 {
                    return Err(StrategyError::Invalid(
                        "split_n needs non-zero positions".into(),
                    ));
                }
                if positions.windows(2).any(|w| w[0] >= w[1]) {
                    return Err(StrategyError::Invalid(
                        "split_n positions must be strictly increasing".into(),
                    ));
                }
                let _ = jitter_ms;
            }
            Primitive::Fake {
                ttl,
                payload_hex,
                repeats,
            } => {
                if *ttl == 0 {
                    return Err(StrategyError::Invalid("fake ttl must be > 0".into()));
                }
                if *repeats == 0 {
                    return Err(StrategyError::Invalid("fake repeats must be > 0".into()));
                }
                decode_hex(payload_hex)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostRule {
    #[serde(default)]
    pub primitives: Vec<Primitive>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Strategy {
    pub schema: u32,
    pub name: String,
    #[serde(default)]
    pub default: Vec<Primitive>,
    #[serde(default)]
    pub position_policy: PositionPolicy,
    #[serde(default)]
    pub hosts: IndexMap<String, HostRule>,
}

impl Strategy {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, StrategyError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| StrategyError::Io {
            path: path.display().to_string(),
            source,
        })?;
        let strategy: Strategy = toml::from_str(&text).map_err(|source| StrategyError::Parse {
            path: path.display().to_string(),
            source,
        })?;
        strategy.validate()?;
        Ok(strategy)
    }

    pub fn validate(&self) -> Result<(), StrategyError> {
        if self.schema != SCHEMA_VERSION {
            return Err(StrategyError::Invalid(format!(
                "unsupported schema {}",
                self.schema
            )));
        }
        if self.name.trim().is_empty() {
            return Err(StrategyError::Invalid("empty strategy name".into()));
        }
        for primitive in self
            .default
            .iter()
            .chain(self.hosts.values().flat_map(|rule| rule.primitives.iter()))
        {
            primitive.validate()?;
        }
        for host in self.hosts.keys() {
            if host.trim().is_empty() {
                return Err(StrategyError::Invalid("empty host pattern".into()));
            }
        }
        Ok(())
    }

    /// Returns the best matching host pattern. A plain pattern and a
    /// leading-dot pattern both match the exact domain and any subdomain.
    /// When several patterns match, the most specific (longest) one wins, so
    /// e.g. a whitelisted subdomain can override a broader blacklisted domain
    /// regardless of the order in the TOML document.
    pub fn matched_pattern(&self, host: &str) -> Option<&str> {
        let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if host.is_empty() {
            return None;
        }
        let mut best: Option<(&str, usize)> = None;
        for pattern in self.hosts.keys() {
            let suffix = pattern.strip_prefix('.').unwrap_or(pattern);
            let suffix = suffix.to_ascii_lowercase();
            if suffix.is_empty() {
                continue;
            }
            let matches = host == suffix || host.ends_with(&format!(".{suffix}"));
            if !matches {
                continue;
            }
            let weight = suffix.len();
            if best.is_none_or(|(_, best_weight)| weight > best_weight) {
                best = Some((pattern.as_str(), weight));
            }
        }
        best.map(|(pattern, _)| pattern)
    }

    pub fn for_host(&self, host: &str) -> &[Primitive] {
        if let Some(pattern) = self.matched_pattern(host) {
            return &self.hosts[pattern].primitives;
        }
        &self.default
    }
}

pub fn decode_hex(text: &str) -> Result<Vec<u8>, StrategyError> {
    let clean: String = text
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != ':')
        .collect();
    if clean.len() % 2 != 0 {
        return Err(StrategyError::Invalid("odd hex length".into()));
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    let bytes = clean.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let hi = hex_digit(pair[0])?;
        let lo = hex_digit(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_digit(b: u8) -> Result<u8, StrategyError> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(StrategyError::Invalid(format!(
            "invalid hex digit {:?}",
            b as char
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_rule_selection_is_suffix_aware() {
        let text = r#"
schema = 1
name = "per_host"
default = [{ type = "split", pos = 1 }]
[hosts.".discord.com"]
primitives = [{ type = "oob", pos = 3 }]
"#;
        let s: Strategy = toml::from_str(text).unwrap();
        s.validate().unwrap();
        assert_eq!(s.for_host("cdn.discord.com"), &[Primitive::Oob { pos: 3 }]);
        assert_eq!(s.for_host("api.x.com"), &[Primitive::Split { pos: 1 }]);
    }

    #[test]
    fn explicit_group_before_suffix_wins_in_literal_order() {
        let mut hosts = IndexMap::new();
        hosts.insert(
            "redirector.googlevideo.com".into(),
            HostRule {
                primitives: vec![Primitive::Split { pos: 1 }, Primitive::Disorder { pos: 1 }],
            },
        );
        hosts.insert(
            "googlevideo.com".into(),
            HostRule {
                primitives: vec![Primitive::Split { pos: 1 }],
            },
        );
        let s = Strategy {
            schema: 1,
            name: "order".into(),
            default: vec![],
            position_policy: Default::default(),
            hosts,
        };
        assert_eq!(
            s.for_host("redirector.googlevideo.com"),
            &[Primitive::Split { pos: 1 }, Primitive::Disorder { pos: 1 }]
        );
        assert_eq!(
            s.for_host("rr1.googlevideo.com"),
            &[Primitive::Split { pos: 1 }]
        );
    }

    #[test]
    fn native_config_selects_explicit_redirector_group() {
        let text = r#"
schema = 1
name = "native-rules"
position_policy = "auto"
default = [{ type = "split", pos = 1 }]
[hosts."redirector.googlevideo.com"]
primitives = [{ type = "split", pos = 1 }, { type = "disorder", pos = 1 }]
[hosts."googlevideo.com"]
primitives = [{ type = "split", pos = 1 }]
"#;
        let s: Strategy = toml::from_str(text).unwrap();
        s.validate().unwrap();
        assert_eq!(
            s.matched_pattern("redirector.googlevideo.com"),
            Some("redirector.googlevideo.com")
        );
        assert_eq!(
            s.for_host("redirector.googlevideo.com"),
            &[Primitive::Split { pos: 1 }, Primitive::Disorder { pos: 1 }]
        );
    }

    #[test]
    fn native_config_suffix_group_is_split_only() {
        let text = r#"
schema = 1
name = "native-rules"
position_policy = "auto"
default = [{ type = "split", pos = 1 }]
[hosts."redirector.googlevideo.com"]
primitives = [{ type = "split", pos = 1 }, { type = "disorder", pos = 1 }]
[hosts."googlevideo.com"]
primitives = [{ type = "split", pos = 1 }]
"#;
        let s: Strategy = toml::from_str(text).unwrap();
        assert_eq!(
            s.matched_pattern("rr1.googlevideo.com"),
            Some("googlevideo.com")
        );
        assert_eq!(
            s.for_host("rr1.googlevideo.com"),
            &[Primitive::Split { pos: 1 }]
        );
    }

    #[test]
    fn most_specific_pattern_wins_and_boundary_is_respected() {
        let mut hosts = IndexMap::new();
        hosts.insert("google.com".into(), HostRule { primitives: vec![] });
        hosts.insert(
            "youtube.com".into(),
            HostRule {
                primitives: vec![Primitive::Oob { pos: 3 }],
            },
        );
        hosts.insert(
            ".x.com".into(),
            HostRule {
                primitives: vec![Primitive::TlsRec { pos: 1 }],
            },
        );
        let s = Strategy {
            schema: 1,
            name: "specificity".into(),
            default: vec![Primitive::Split { pos: 1 }],
            position_policy: Default::default(),
            hosts,
        };
        assert_eq!(s.matched_pattern("www.youtube.com"), Some("youtube.com"));
        assert_eq!(s.matched_pattern("www.google.com"), Some("google.com"));
        assert_eq!(s.matched_pattern("x.com"), Some(".x.com"));
        assert_eq!(s.matched_pattern("api.x.com"), Some(".x.com"));
        assert_eq!(s.matched_pattern("notx.com"), None);
        assert_eq!(s.matched_pattern("example.org"), None);
    }

    #[test]
    fn loads_repository_strategy() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("strategies/per_host_yt.toml");
        let s = Strategy::load(path).unwrap();
        assert_eq!(s.name, "per_host_yt");
        assert_eq!(s.for_host("api.x.com"), &[Primitive::Split { pos: 1 }]);
        assert_eq!(s.for_host("cdn.discord.com"), &[Primitive::Oob { pos: 3 }]);
        assert_eq!(
            s.for_host("redirector.googlevideo.com"),
            &[Primitive::Oob { pos: 3 }]
        );
    }

    #[test]
    fn parses_oob_fixed_primitive() {
        let text = r#"
schema = 1
name = "x-fixed"
position_policy = "auto"
default = []
[hosts."x.com"]
primitives = [{ type = "oob_fixed", pos = 3 }]
"#;
        let s: Strategy = toml::from_str(text).unwrap();
        s.validate().unwrap();
        assert_eq!(
            s.for_host("api.x.com"),
            &[Primitive::OobFixed { pos: 3 }]
        );
    }

    #[test]
    fn rejects_bad_fake_ttl_and_hex() {
        let text = r#"
schema = 1
name = "bad"
default = [{ type = "fake", ttl = 0, payload_hex = "zz" }]
"#;
        let s: Strategy = toml::from_str(text).unwrap();
        assert!(s.validate().is_err());
    }
}
