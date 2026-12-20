//! Stage-1 core: strategy model, SOCKS5, relay, TLS reassembly, primitives,
//! replay records and QUIC Initial decryption.
//!
//! The crate is intentionally independent of `dpi-sim`; the simulator is the
//! test oracle, not a production dependency.

pub mod backoff;
pub mod error;
pub mod fallback;
pub mod hotswap;
pub mod pipeline;
pub mod primitives;
pub mod quic;
pub mod relay;
pub mod replay;
pub mod server;
pub mod socks5;
pub mod strategy;
pub mod tls;
pub mod writer;

pub use error::{ErrorKind, ProbeError};
pub use strategy::{Primitive, Strategy};
pub mod hedging;

pub mod tun;
