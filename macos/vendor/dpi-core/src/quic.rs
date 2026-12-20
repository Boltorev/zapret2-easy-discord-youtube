//! RFC 9001 QUIC Initial decryption and SNI extraction.
//!
//! Supports QUIC v1 and v2 Initial packets. Header protection and payload
//! protection use AES-128; the initial secrets are derived from the client
//! DCID with HKDF-SHA256. This is the Stage-1 replacement for the structural
//! parser in `dpi-sim`.

use aes::cipher::BlockEncrypt;
use aes::Aes128;
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes128Gcm, Nonce};
use hkdf::Hkdf;
use sha2::Sha256;
use thiserror::Error;

const V1_SALT: [u8; 20] = [
    0x38, 0x76, 0x2c, 0xf7, 0xf5, 0x59, 0x34, 0xb3, 0x4d, 0x17, 0x9a, 0xe6, 0xa4, 0xc8, 0x0c, 0xad,
    0xcc, 0xbb, 0x7f, 0x0a,
];
const V2_SALT: [u8; 20] = [
    0x0d, 0xed, 0xe3, 0xde, 0xf7, 0x00, 0xa6, 0xdb, 0x81, 0x93, 0x81, 0xbe, 0x6e, 0x26, 0x9d, 0xcb,
    0xf9, 0xbd, 0x2e, 0xd9,
];
const VERSION_1: u32 = 1;
const VERSION_2: u32 = 0x6b33_4a5a;

#[derive(Debug, Error)]
pub enum QuicError {
    #[error("truncated QUIC packet at offset {0}")]
    Truncated(usize),
    #[error("not a QUIC long-header Initial")]
    NotInitial,
    #[error("unsupported QUIC version {0:#010x}")]
    Version(u32),
    #[error("invalid varint")]
    Varint,
    #[error("header protection sample unavailable")]
    NoSample,
    #[error("AEAD failure")]
    Aead,
    #[error("TLS inside QUIC: {0}")]
    Tls(String),
}

/// RFC 9001 5.8 Retry integrity tag verification.
pub fn verify_retry_integrity(packet: &[u8], original_dcid: &[u8]) -> Result<bool, QuicError> {
    if packet.len() < 5 + 1 + 1 + 16 || packet[0] & 0xf0 != 0xf0 {
        return Err(QuicError::NotInitial);
    }
    let version = u32::from_be_bytes([packet[1], packet[2], packet[3], packet[4]]);
    if version != VERSION_1 && version != VERSION_2 {
        return Err(QuicError::Version(version));
    }
    let tag = &packet[packet.len() - 16..];
    let without_tag = &packet[..packet.len() - 16];
    let mut pseudo = Vec::with_capacity(1 + original_dcid.len() + without_tag.len());
    pseudo.push(original_dcid.len() as u8);
    pseudo.extend_from_slice(original_dcid);
    pseudo.extend_from_slice(without_tag);

    // RFC 9001 5.8: fixed AES-128 key and nonce for the Retry Integrity Tag.
    const RETRY_KEY: [u8; 16] = [
        0xbe, 0x0c, 0x69, 0x0b, 0x9f, 0x66, 0x57, 0x5a, 0x1d, 0x76, 0x6b, 0x54, 0xe3, 0x68, 0xc8,
        0x4e,
    ];
    const RETRY_NONCE: [u8; 12] = [
        0x46, 0x15, 0x99, 0xd3, 0x5d, 0x63, 0x2b, 0xf2, 0x23, 0x98, 0x25, 0xbb,
    ];
    let aead = <Aes128Gcm as aes_gcm::KeyInit>::new_from_slice(&RETRY_KEY).expect("retry key");
    let expected = aead
        .encrypt(
            Nonce::from_slice(&RETRY_NONCE),
            Payload {
                msg: &[],
                aad: &pseudo,
            },
        )
        .map_err(|_| QuicError::Aead)?;
    Ok(expected.as_slice() == tag)
}

/// At most one Retry per connection attempt (RFC 9000 17.2.5.2).
#[derive(Debug, Default)]
pub struct RetryGuard {
    seen: bool,
}

impl RetryGuard {
    pub fn accept(&mut self, integrity_ok: bool) -> bool {
        if self.seen || !integrity_ok {
            return false;
        }
        self.seen = true;
        true
    }

    pub fn seen(&self) -> bool {
        self.seen
    }
}

/// Explicit path <-> key-line index. A 4-tuple (`path`) is not a connection:
/// one path can carry several DCID key lines, and one DCID can appear on many
/// paths. Cache keys are `(path, dcid)`, never path alone.
#[derive(Debug, Default)]
pub struct PathKeyIndex {
    entries: std::collections::BTreeMap<(String, String), String>,
}

impl PathKeyIndex {
    pub fn insert(&mut self, path: &str, dcid: &str, key_line: &str) {
        self.entries
            .insert((path.to_string(), dcid.to_string()), key_line.to_string());
    }

    pub fn lookup(&self, path: &str, dcid: &str) -> Option<&str> {
        self.entries
            .get(&(path.to_string(), dcid.to_string()))
            .map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecryptedInitial {
    pub version: u32,
    pub dcid: Vec<u8>,
    /// Raw CRYPTO frame bytes in this packet (for cross-packet reassembly).
    pub crypto: Vec<u8>,
    pub packet_number: u64,
    pub pn_offset: usize,
    pub crypto_offset: usize,
    pub sni: Option<String>,
    pub crypto_len: usize,
}

struct VarintReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> VarintReader<'a> {
    fn new(buf: &'a [u8], pos: usize) -> Self {
        Self { buf, pos }
    }

    fn varint(&mut self) -> Result<u64, QuicError> {
        if self.pos >= self.buf.len() {
            return Err(QuicError::Truncated(self.pos));
        }
        let first = self.buf[self.pos];
        let len = 1usize << (first >> 6);
        if self.pos + len > self.buf.len() {
            return Err(QuicError::Truncated(self.pos));
        }
        let mut value = (first & 0x3f) as u64;
        for b in &self.buf[self.pos + 1..self.pos + len] {
            value = (value << 8) | *b as u64;
        }
        self.pos += len;
        Ok(value)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], QuicError> {
        if self.pos + n > self.buf.len() {
            return Err(QuicError::Truncated(self.pos));
        }
        let out = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }
}

fn expand_label(secret: &[u8], label: &str, out_len: usize) -> Vec<u8> {
    let hk = Hkdf::<Sha256>::from_prk(secret).expect("prk length");
    let full = format!("tls13 {label}");
    let mut info = Vec::with_capacity(4 + full.len());
    info.extend_from_slice(&(out_len as u16).to_be_bytes());
    info.push(full.len() as u8);
    info.extend_from_slice(full.as_bytes());
    info.push(0);
    let mut out = vec![0u8; out_len];
    hk.expand(&info, &mut out).expect("hkdf expand");
    out
}

fn initial_secrets(dcid: &[u8], version: u32) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let (salt, prefix) = if version == VERSION_2 {
        (&V2_SALT[..], "quicv2")
    } else {
        (&V1_SALT[..], "quic")
    };
    let (initial, _) = Hkdf::<Sha256>::extract(Some(salt), dcid);
    let client_label = if version == VERSION_2 {
        "quicv2 client in"
    } else {
        "client in"
    };
    let client = expand_label(initial.as_slice(), client_label, 32);
    let key = expand_label(&client, &format!("{prefix} key"), 16);
    let iv = expand_label(&client, &format!("{prefix} iv"), 12);
    let hp = expand_label(&client, &format!("{prefix} hp"), 16);
    (key, iv, hp)
}

/// Decrypt one client->server Initial and extract SNI from the CRYPTO stream.
pub fn decrypt_initial(bytes: &[u8]) -> Result<DecryptedInitial, QuicError> {
    decrypt_initial_with_key_dcid(bytes, None)
}

/// Decrypt with an explicit Initial-key DCID. After a Retry, the packet's
/// DCID is the Retry SCID while the keys remain bound to the first client
/// Initial DCID; callers that track that original use this entry point.
pub fn decrypt_initial_with_key_dcid(
    bytes: &[u8],
    key_dcid: Option<&[u8]>,
) -> Result<DecryptedInitial, QuicError> {
    if bytes.len() < 7 {
        return Err(QuicError::Truncated(0));
    }
    let first = bytes[0];
    if first & 0x80 == 0 || first & 0x40 == 0 {
        return Err(QuicError::NotInitial);
    }
    let version = u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
    if version != VERSION_1 && version != VERSION_2 {
        return Err(QuicError::Version(version));
    }
    let type_bits = (first >> 4) & 0x03;
    let expected = if version == VERSION_1 { 0 } else { 1 };
    if type_bits != expected {
        return Err(QuicError::NotInitial);
    }

    let mut pos = 5usize;
    let dcid_len = *bytes.get(pos).ok_or(QuicError::Truncated(pos))? as usize;
    pos += 1;
    if dcid_len > 20 || pos + dcid_len > bytes.len() {
        return Err(QuicError::Truncated(pos));
    }
    let dcid = bytes[pos..pos + dcid_len].to_vec();
    pos += dcid_len;
    let scid_len = *bytes.get(pos).ok_or(QuicError::Truncated(pos))? as usize;
    pos += 1;
    if scid_len > 20 || pos + scid_len > bytes.len() {
        return Err(QuicError::Truncated(pos));
    }
    pos += scid_len;

    let mut r = VarintReader::new(bytes, pos);
    let token_len = r.varint()? as usize;
    r.take(token_len)?;
    let payload_len = r.varint()? as usize;
    let pn_offset = r.pos;
    if pn_offset + payload_len > bytes.len() {
        return Err(QuicError::Truncated(pn_offset));
    }
    let packet_end = pn_offset + payload_len;

    if pn_offset + 4 + 16 > packet_end {
        return Err(QuicError::NoSample);
    }
    let sample = &bytes[pn_offset + 4..pn_offset + 20];
    let secret_dcid = key_dcid.unwrap_or(&dcid);
    let (key, iv, hp) = initial_secrets(secret_dcid, version);
    let hp_cipher = <Aes128 as aes::cipher::KeyInit>::new_from_slice(&hp).expect("hp key");
    let mut block = aes::cipher::Block::<Aes128>::clone_from_slice(sample);
    hp_cipher.encrypt_block(&mut block);
    let mask = block;

    let mut header = bytes[..packet_end].to_vec();
    header[0] ^= mask[0] & 0x0f;
    let pn_len = ((header[0] & 0x03) + 1) as usize;
    if pn_offset + pn_len > packet_end {
        return Err(QuicError::Truncated(pn_offset));
    }
    for i in 0..pn_len {
        header[pn_offset + i] ^= mask[1 + i];
    }
    let mut pn: u64 = 0;
    for b in &header[pn_offset..pn_offset + pn_len] {
        pn = (pn << 8) | *b as u64;
    }

    let aad = &header[..pn_offset + pn_len];
    let ciphertext = &bytes[pn_offset + pn_len..packet_end];
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&iv);
    let pn_bytes = pn.to_be_bytes();
    for i in 0..8 {
        nonce[4 + i] ^= pn_bytes[i];
    }
    let aead = <Aes128Gcm as aes_gcm::KeyInit>::new_from_slice(&key).expect("key");
    let plain = aead
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| QuicError::Aead)?;

    let (crypto, crypto_offset) = collect_crypto(&plain)?;
    let sni = parse_crypto_hello(&crypto);
    Ok(DecryptedInitial {
        version,
        dcid,
        crypto: crypto.clone(),
        packet_number: pn,
        pn_offset,
        crypto_offset,
        sni,
        crypto_len: crypto.len(),
    })
}

#[derive(Debug, Clone)]
pub struct InitialKeys {
    pub key: Vec<u8>,
    pub iv: Vec<u8>,
    pub hp: Vec<u8>,
}

pub fn initial_keys(dcid: &[u8], version: u32) -> InitialKeys {
    let (key, iv, hp) = initial_secrets(dcid, version);
    InitialKeys { key, iv, hp }
}

/// Ordered CRYPTO reassembly for one QUIC Initial key line.
#[derive(Debug, Default)]
pub struct CryptoStream {
    chunks: std::collections::BTreeMap<usize, Vec<u8>>,
    contiguous: usize,
    bytes: Vec<u8>,
}

impl CryptoStream {
    /// Feed one CRYPTO frame at `offset`; returns the assembled client hello
    /// once the contiguous prefix parses (works for PQ >1250-byte hellos split
    /// across Initials).
    pub fn push(&mut self, offset: usize, data: &[u8]) -> Option<Vec<u8>> {
        if data.is_empty() {
            return None;
        }
        if offset <= self.contiguous {
            let end = offset + data.len();
            if end > self.contiguous {
                let skip = self.contiguous - offset;
                let add = &data[skip..];
                self.bytes.extend_from_slice(add);
                self.contiguous += add.len();
                while let Some(next) = self.chunks.remove(&self.contiguous) {
                    self.bytes.extend_from_slice(&next);
                    self.contiguous += next.len();
                }
            }
        } else {
            self.chunks.entry(offset).or_insert_with(|| data.to_vec());
        }
        if self.bytes.len() < 5 || crate::tls::parse_client_hello(&self.bytes).is_err() {
            return None;
        }
        Some(self.bytes.clone())
    }
}

/// Stage-2 connection state: `(path, dcid) -> initial key line`, plus one
/// CRYPTO reassembler per `(path, key_line)`. Never key a cache by path alone.
#[derive(Debug, Default)]
pub struct ConnectionManager {
    key_lines: std::collections::BTreeMap<(String, String), Vec<u8>>,
    keys: std::collections::BTreeMap<(String, String), InitialKeys>,
    crypto: std::collections::BTreeMap<(String, String), CryptoStream>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionUpdate {
    pub key_line: Vec<u8>,
    pub packet_number: u64,
    pub crypto_offset: usize,
    pub sni: Option<String>,
    pub reassembled_hello: bool,
}

impl ConnectionManager {
    pub fn key_line(&self, path: &str, dcid: &[u8]) -> Option<&[u8]> {
        self.key_lines
            .get(&(path.to_string(), hex(dcid)))
            .map(Vec::as_slice)
    }

    pub fn keys(&self) -> usize {
        self.keys.len()
    }

    fn packet_dcid(packet: &[u8]) -> Option<Vec<u8>> {
        if packet.len() < 7 {
            return None;
        }
        let len = packet[5] as usize;
        if len > 20 || 6 + len > packet.len() {
            return None;
        }
        Some(packet[6..6 + len].to_vec())
    }

    pub fn observe(&mut self, path: &str, packet: &[u8]) -> Option<ConnectionUpdate> {
        let dcid = Self::packet_dcid(packet)?;
        let mut candidates = vec![dcid.clone()];
        for ((p, _), key) in &self.key_lines {
            if p == path && !candidates.contains(key) {
                candidates.push(key.clone());
            }
        }
        let mut decrypted = None;
        let mut key_line = None;
        for key in candidates {
            if let Ok(d) = decrypt_initial_with_key_dcid(packet, Some(&key)) {
                decrypted = Some(d);
                key_line = Some(key);
                break;
            }
        }
        let d = decrypted?;
        let key = key_line?;
        let path_s = path.to_string();
        self.key_lines
            .insert((path_s.clone(), hex(&dcid)), key.clone());
        self.keys
            .entry((path_s.clone(), hex(&key)))
            .or_insert_with(|| initial_keys(&key, d.version));
        let stream = self.crypto.entry((path_s.clone(), hex(&key))).or_default();
        let assembled = stream.push(d.crypto_offset, &d.crypto);
        let (sni, reassembled) = match assembled {
            Some(hello) => (
                crate::tls::parse_client_hello(&hello)
                    .ok()
                    .and_then(|h| h.sni),
                true,
            ),
            None => (d.sni, false),
        };
        Some(ConnectionUpdate {
            key_line: key,
            packet_number: d.packet_number,
            crypto_offset: d.crypto_offset,
            sni,
            reassembled_hello: reassembled,
        })
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn collect_crypto(plain: &[u8]) -> Result<(Vec<u8>, usize), QuicError> {
    let mut r = VarintReader::new(plain, 0);
    let mut crypto = Vec::new();
    let mut crypto_offset = 0usize;
    while r.pos < plain.len() {
        let frame_type = match r.varint() {
            Ok(v) => v,
            Err(_) => break,
        };
        match frame_type {
            0x00 => continue, // PADDING
            0x01 => {}        // PING
            0x02 | 0x03 => {
                // ACK / ACK_ECN; no CRYPTO bytes, but it can precede CRYPTO.
                let _largest = r.varint()?;
                let _delay = r.varint()?;
                let ranges = r.varint()?;
                let _first = r.varint()?;
                for _ in 0..ranges {
                    let _gap = r.varint()?;
                    let _range = r.varint()?;
                }
                if frame_type == 0x03 {
                    let _ect0 = r.varint()?;
                    let _ect1 = r.varint()?;
                    let _ce = r.varint()?;
                }
            }
            0x06 => {
                let offset = r.varint()? as usize;
                let len = r.varint()? as usize;
                let data = r.take(len)?;
                crypto_offset = offset;
                if crypto.len() < offset + len {
                    crypto.resize(offset + len, 0);
                }
                crypto[offset..offset + len].copy_from_slice(data);
            }
            _ => break, // ACK/other frames are not needed for the first flight
        }
    }
    Ok((crypto, crypto_offset))
}

/// QUIC CRYPTO carries the TLS handshake message without the TLS record
/// header. Wrap the first ClientHello in a record so the same strict parser
/// can be reused.
fn parse_crypto_hello(crypto: &[u8]) -> Option<String> {
    if crypto.len() < 4 || crypto[0] != 0x01 {
        return None;
    }
    let len = ((crypto[1] as usize) << 16) | ((crypto[2] as usize) << 8) | crypto[3] as usize;
    if crypto.len() < 4 + len {
        return None;
    }
    let mut record = vec![0x16, 0x03, 0x01];
    record.extend_from_slice(&((4 + len) as u16).to_be_bytes());
    record.extend_from_slice(&crypto[..4 + len]);
    crate::tls::parse_client_hello(&record).ok()?.sni
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decrypts_real_chrome_initial() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../dpi-sim/fixtures/quic/real_quic_chrome_v1_1048cb64d3b9.bin");
        let bytes = std::fs::read(path).expect("fixture");
        let out = decrypt_initial(&bytes).expect("decrypt");
        assert_eq!(out.version, VERSION_1);
        assert_eq!(out.dcid.len(), 8);
        assert!(out.crypto_len > 100);
        assert!(out.sni.is_some(), "SNI must be extracted");
    }

    #[test]
    fn rfc9001_initial_secrets_match() {
        let (key, iv, hp) = initial_secrets(&hex_bytes("8394c8f03e515708"), VERSION_1);
        assert_eq!(key, hex_bytes("1f369613dd76d5467730efcbe3b1a22d"));
        assert_eq!(iv, hex_bytes("fa044b2f42a3fd3b46fb255c"));
        assert_eq!(hp, hex_bytes("9f50449e04a0e810283a1e9933adedd2"));
    }

    #[test]
    fn decrypts_rfc9001_client_initial() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures/rfc9001_client_initial.bin");
        let bytes = std::fs::read(path).expect("RFC fixture");
        let out = decrypt_initial(&bytes).expect("RFC decrypt");
        assert_eq!(out.version, VERSION_1);
        assert_eq!(out.dcid, hex_bytes("8394c8f03e515708"));
        assert_eq!(out.sni.as_deref(), Some("example.com"));
        assert!(out.crypto_len > 100);
    }

    fn hex_bytes(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn decrypts_all_chrome_initial_fixtures() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../dpi-sim/fixtures/quic");
        let mut total = 0;
        let mut with_sni = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if !path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("real_quic_chrome_v1_")
                || path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .contains("truncated")
            {
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            match decrypt_initial(&bytes) {
                Ok(out) => {
                    total += 1;
                    if out.sni.is_some() {
                        with_sni += 1;
                    }
                }
                Err(e) => {
                    // Post-Retry Initial: packet DCID is the Retry SCID, but
                    // keys are bound to the first client Initial DCID.
                    let name = path.file_name().unwrap().to_string_lossy();
                    let original = if name.contains("e442b8e8") {
                        Some(hex_bytes("a442b8e8fb589bab"))
                    } else if name.contains("e943753d") {
                        Some(hex_bytes("2943753dc9a7a5fa"))
                    } else if name.contains("f048cb64") {
                        Some(hex_bytes("1048cb64d3b960ef"))
                    } else {
                        None
                    };
                    if let Some(original) = original {
                        let out = decrypt_initial_with_key_dcid(&bytes, Some(&original))
                            .unwrap_or_else(|_| panic!("{}: {e}", path.display()));
                        total += 1;
                        if out.sni.is_some() {
                            with_sni += 1;
                        }
                    } else {
                        eprintln!("skip {}: {e}", path.display());
                    }
                }
            }
        }
        assert_eq!(total, 8, "only {total} Chrome Initials decrypted");
        // Several captures are one packet of a ClientHello split over multiple
        // Initials (PQ key share >1250 bytes); only complete ones carry SNI.
        assert!(with_sni >= 2, "only {with_sni}/{total} had SNI");
    }

    #[test]
    fn path_key_index_many_to_many() {
        let mut idx = PathKeyIndex::default();
        // one DCID on two paths
        idx.insert("p1", "dcidA", "keyA");
        idx.insert("p2", "dcidA", "keyA");
        assert_eq!(idx.lookup("p1", "dcidA"), Some("keyA"));
        assert_eq!(idx.lookup("p2", "dcidA"), Some("keyA"));
        // two DCIDs on one path
        idx.insert("p1", "dcidB", "keyB");
        assert_eq!(idx.lookup("p1", "dcidB"), Some("keyB"));
        assert_ne!(idx.lookup("p1", "dcidA"), idx.lookup("p1", "dcidB"));
    }

    #[test]
    fn rejects_short_packet() {
        assert!(matches!(
            decrypt_initial(&[0xc0; 5]),
            Err(QuicError::Truncated(_))
        ));
    }
}
