use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    NoNetwork,
    NoRoute,
    DnsFailure,
    TcpReset,
    TlsFailure,
    QuicFailure,
    UpstreamTimeout,
    ProxyFailure,
    LocalProxyRefused,
    EngineRestarting,
    TargetRefused,
    TargetDown,
    Unknown,
}

impl ErrorKind {
    pub const ALL: [ErrorKind; 13] = [
        ErrorKind::NoNetwork,
        ErrorKind::NoRoute,
        ErrorKind::DnsFailure,
        ErrorKind::TcpReset,
        ErrorKind::TlsFailure,
        ErrorKind::QuicFailure,
        ErrorKind::UpstreamTimeout,
        ErrorKind::ProxyFailure,
        ErrorKind::LocalProxyRefused,
        ErrorKind::EngineRestarting,
        ErrorKind::TargetRefused,
        ErrorKind::TargetDown,
        ErrorKind::Unknown,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::NoNetwork => "no_network",
            ErrorKind::NoRoute => "no_route",
            ErrorKind::DnsFailure => "dns_failure",
            ErrorKind::TcpReset => "tcp_reset",
            ErrorKind::TlsFailure => "tls_failure",
            ErrorKind::QuicFailure => "quic_failure",
            ErrorKind::UpstreamTimeout => "upstream_timeout",
            ErrorKind::ProxyFailure => "proxy_failure",
            ErrorKind::LocalProxyRefused => "local_proxy_refused",
            ErrorKind::EngineRestarting => "engine_restarting",
            ErrorKind::TargetRefused => "target_refused",
            ErrorKind::TargetDown => "target_down",
            ErrorKind::Unknown => "unknown",
        }
    }

    pub fn is_strategy_failure(self) -> bool {
        matches!(
            self,
            ErrorKind::TcpReset | ErrorKind::TlsFailure | ErrorKind::QuicFailure
        )
    }

    pub fn counts_as_service_failure(self) -> bool {
        !matches!(
            self,
            ErrorKind::LocalProxyRefused | ErrorKind::EngineRestarting
        )
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Resolve,
    Connect,
    Handshake,
    Data,
    Proxy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeError {
    pub kind: ErrorKind,
    pub phase: Phase,
    pub detail: String,
}

impl ProbeError {
    pub fn new(kind: ErrorKind, phase: Phase, detail: impl Into<String>) -> Self {
        Self {
            kind,
            phase,
            detail: detail.into(),
        }
    }

    pub fn dns(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::DnsFailure, Phase::Resolve, detail)
    }

    pub fn no_route(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::NoRoute, Phase::Connect, detail)
    }

    pub fn reset(phase: Phase, detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::TcpReset, phase, detail)
    }

    pub fn timeout(phase: Phase, detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::UpstreamTimeout, phase, detail)
    }

    pub fn local_proxy_refused(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::LocalProxyRefused, Phase::Proxy, detail)
    }
}

impl fmt::Display for ProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at {:?}: {}", self.kind, self.phase, self.detail)
    }
}

impl std::error::Error for ProbeError {}
