//! TLS 1.3 (inside QUIC) between HomeKVM PCs.
//!
//! Both sides present their self-signed certificate (mutual TLS). The TLS layer
//! checks that each side really holds the key for the certificate it shows (the
//! handshake signature), but doesn't judge *who* it is: there is no certificate
//! authority. That decision happens right after the handshake: the peer's
//! certificate fingerprint is its ID, and only IDs the user paired (after
//! comparing a 6-digit code) are trusted.

use crate::identity::Identity;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use std::sync::Arc;
use std::time::Duration;

const ALPN: &[u8] = b"homekvm/1";

#[derive(Debug)]
struct PeerCert(Arc<CryptoProvider>);

impl ServerCertVerifier for PeerCert {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // Identity is checked by fingerprint after the handshake (see module docs).
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

impl ClientCertVerifier for PeerCert {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        // Identity is checked by fingerprint after the handshake (see module docs).
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// aws-lc-rs, for post-quantum key exchange: X25519MLKEM768 first, then X25519 as before,
/// so a PC still on ring (0.12 and before) connects just as it did.
pub(crate) fn provider() -> Arc<CryptoProvider> {
    use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
    Arc::new(CryptoProvider { kx_groups: vec![kx_group::X25519MLKEM768, kx_group::X25519], ..default_provider() })
}

fn transport() -> Arc<quinn::TransportConfig> {
    let mut t = quinn::TransportConfig::default();
    // Notice a PC that went away within ~15 s; keep idle links open.
    t.keep_alive_interval(Some(Duration::from_secs(4)));
    t.max_idle_timeout(Some(quinn::IdleTimeout::try_from(Duration::from_secs(15)).expect("valid timeout")));
    // What the other side may make this PC hold, kept to what HomeKVM uses: the control
    // stream plus a few file fetches (two-way), a few clipboard copies (one-way), and
    // buffers that are plenty on a home network. QUIC's defaults allow about 125 MB per
    // connection. No datagrams: HomeKVM doesn't use them.
    t.max_concurrent_bidi_streams(16u32.into());
    t.max_concurrent_uni_streams(4u32.into());
    t.stream_receive_window((2u32 * 1024 * 1024).into());
    t.receive_window((8u32 * 1024 * 1024).into());
    t.datagram_receive_buffer_size(None);
    Arc::new(t)
}

pub fn server(me: &Identity) -> Result<quinn::ServerConfig, String> {
    let p = provider();
    let mut tls = rustls::ServerConfig::builder_with_provider(p.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .with_client_cert_verifier(Arc::new(PeerCert(p)))
        .with_single_cert(vec![me.cert.clone()], me.key())
        .map_err(|e| e.to_string())?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let quic = quinn::crypto::rustls::QuicServerConfig::try_from(tls).map_err(|e| e.to_string())?;
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(quic));
    config.transport_config(transport());
    // Connection attempts waiting for an answer: a home network never needs many.
    config.max_incoming(64);
    config.incoming_buffer_size(64 * 1024);
    config.incoming_buffer_size_total(4 * 1024 * 1024);
    Ok(config)
}

pub fn client(me: &Identity) -> Result<quinn::ClientConfig, String> {
    let p = provider();
    let mut tls = rustls::ClientConfig::builder_with_provider(p.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PeerCert(p)))
        .with_client_auth_cert(vec![me.cert.clone()], me.key())
        .map_err(|e| e.to_string())?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let quic = quinn::crypto::rustls::QuicClientConfig::try_from(tls).map_err(|e| e.to_string())?;
    let mut config = quinn::ClientConfig::new(Arc::new(quic));
    config.transport_config(transport());
    Ok(config)
}

/// The peer's ID: the fingerprint of the certificate it proved it owns.
pub fn peer_id(conn: &quinn::Connection) -> Option<String> {
    let any = conn.peer_identity()?;
    let certs = any.downcast::<Vec<CertificateDer<'static>>>().ok()?;
    certs.first().map(|c| crate::identity::fingerprint(c.as_ref()))
}

// ---- Pairing code ------------------------------------------------------------------------
//
// Both PCs show a 6-digit code made from their TLS session and two random values, one
// from each PC. The PC that starts commits to its value (sends only its hash) before it
// sees the other one, and reveals it last. So nobody, not even a device in the middle
// that runs both TLS sessions itself, can steer the codes: whatever it picks, the two
// codes match only by a one-in-a-million chance per attempt, and every attempt shows
// on both screens.

pub type Nonce = [u8; 32];

/// A new random value for pairing.
pub fn new_nonce() -> Option<Nonce> {
    use ring::rand::SecureRandom;
    let mut n = [0u8; 32];
    ring::rand::SystemRandom::new().fill(&mut n).ok()?;
    Some(n)
}

/// What the starting PC sends first: the hash of its random value.
pub fn commit(nonce: &Nonce) -> Nonce {
    let mut out = [0u8; 32];
    out.copy_from_slice(ring::digest::digest(&ring::digest::SHA256, nonce).as_ref());
    out
}

/// The code both PCs show. `started` is the value of the PC that started, `answered` the
/// other PC's.
pub fn pairing_code(conn: &quinn::Connection, a: &str, b: &str, started: &Nonce, answered: &Nonce) -> Option<String> {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    let mut session = [0u8; 32];
    conn.export_keying_material(&mut session, b"homekvm pairing code v2", format!("{lo}{hi}").as_bytes()).ok()?;
    Some(code_from(&session, started, answered))
}

fn code_from(session: &[u8; 32], started: &Nonce, answered: &Nonce) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    ctx.update(b"homekvm pairing code v2");
    ctx.update(session);
    ctx.update(started);
    ctx.update(answered);
    let hash = ctx.finish();
    let mut first = [0u8; 8];
    first.copy_from_slice(&hash.as_ref()[..8]);
    let n = u64::from_be_bytes(first) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 64 hex characters back into 32 bytes.
pub fn from_hex(s: &str) -> Option<Nonce> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_depend_on_everything() {
        let (s, a, b) = ([1u8; 32], [2u8; 32], [3u8; 32]);
        let code = code_from(&s, &a, &b);
        assert_eq!(code.len(), 7);
        assert_eq!(code, code_from(&s, &a, &b));
        assert_ne!(code, code_from(&[9u8; 32], &a, &b));
        assert_ne!(code, code_from(&s, &b, &a));
        assert_ne!(code, code_from(&s, &a, &[4u8; 32]));
    }

    #[test]
    fn commit_and_hex() {
        let n = [7u8; 32];
        assert_eq!(commit(&n), commit(&n));
        assert_ne!(commit(&n), commit(&[8u8; 32]));
        assert_eq!(from_hex(&to_hex(&n)), Some(n));
        assert_eq!(from_hex("zz"), None);
        assert_eq!(from_hex(&"g".repeat(64)), None);
        assert_ne!(new_nonce(), new_nonce());
    }
}

#[cfg(test)]
mod key_exchange_tests {
    use rustls::crypto::CryptoProvider;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use rustls::NamedGroup;
    use std::sync::Arc;

    /// A full TLS 1.3 handshake in memory; the key exchange both ends agreed on.
    fn handshake(client: CryptoProvider, server: CryptoProvider) -> NamedGroup {
        let made = rcgen::generate_simple_self_signed(vec!["homekvm".to_string()]).expect("certificate");
        let cert = CertificateDer::from(made.cert.der().to_vec());
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert.clone()).expect("root");
        let sc = rustls::ServerConfig::builder_with_provider(Arc::new(server))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .expect("server versions")
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .expect("server cert");
        let cc = rustls::ClientConfig::builder_with_provider(Arc::new(client))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .expect("client versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        let mut c = rustls::ClientConnection::new(Arc::new(cc), "homekvm".try_into().expect("name")).expect("client");
        let mut s = rustls::ServerConnection::new(Arc::new(sc)).expect("server");
        for _ in 0..10 {
            let mut buf = Vec::new();
            while c.wants_write() {
                c.write_tls(&mut buf).expect("client write");
            }
            let mut rd = &buf[..];
            while !rd.is_empty() {
                s.read_tls(&mut rd).expect("server read");
            }
            s.process_new_packets().expect("server handshake");
            let mut buf = Vec::new();
            while s.wants_write() {
                s.write_tls(&mut buf).expect("server write");
            }
            let mut rd = &buf[..];
            while !rd.is_empty() {
                c.read_tls(&mut rd).expect("client read");
            }
            c.process_new_packets().expect("client handshake");
            if !c.is_handshaking() && !s.is_handshaking() {
                break;
            }
        }
        assert!(!c.is_handshaking() && !s.is_handshaking(), "handshake didn't finish");
        let group = c.negotiated_key_exchange_group().expect("client group").name();
        assert_eq!(group, s.negotiated_key_exchange_group().expect("server group").name());
        group
    }

    /// Two new PCs use post-quantum key exchange; with a PC still on ring (0.12 and
    /// before), either way round, they agree on X25519 as today.
    #[test]
    fn old_and_new_pcs_agree() {
        #[allow(deprecated)]
        let ring = rustls::crypto::ring::default_provider;
        let new = || CryptoProvider::clone(&super::provider());
        assert_eq!(handshake(new(), new()), NamedGroup::X25519MLKEM768);
        assert_eq!(handshake(new(), ring()), NamedGroup::X25519);
        assert_eq!(handshake(ring(), new()), NamedGroup::X25519);
        // Two PCs on ring: classical only (rustls 0.23.48 ranks secp384r1 first there).
        assert_ne!(handshake(ring(), ring()), NamedGroup::X25519MLKEM768);
    }
}
