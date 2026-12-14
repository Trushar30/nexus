//! QUIC transport: self-signed identities, mutual TLS with fingerprint pinning, and
//! length-delimited `Envelope` framing.
//!
//! One long-lived QUIC connection per peer. The dialer opens a single bidirectional
//! *control stream* and both sides exchange `Hello`; every envelope after that is one
//! length-prefixed protobuf frame on that stream. QUIC keepalives (30 s) hold NAT/Wi-Fi
//! state open so idle peers stay connected without application-level polling.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use futures::{SinkExt, StreamExt};
use prost::Message;
use quinn::{Connection, Endpoint, RecvStream, SendStream};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use sha2::{Digest, Sha256};
use tokio_util::codec::{FramedRead, FramedWrite, LengthDelimitedCodec};

use crate::error::{Error, Result};
use crate::proto::Envelope;
use crate::store::Identity;

pub const ALPN: &[u8] = b"nexus/1";
pub const SERVER_NAME: &str = "nexus.local";
pub const KEEPALIVE: Duration = Duration::from_secs(30);
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(90);
/// Largest envelope accepted on the control stream (file data will move to side streams).
pub const MAX_FRAME: usize = 4 * 1024 * 1024;

pub type FrameReader = FramedRead<RecvStream, LengthDelimitedCodec>;
pub type FrameWriter = FramedWrite<SendStream, LengthDelimitedCodec>;

/// Create a fresh self-signed identity.
pub fn generate_identity() -> Result<Identity> {
    let ck = rcgen::generate_simple_self_signed(vec![SERVER_NAME.to_string()])?;
    Ok(Identity { cert_der: ck.cert.der().to_vec(), key_der: ck.key_pair.serialize_der() })
}

/// SHA-256 of a certificate's DER encoding.
pub fn fingerprint(cert_der: &[u8]) -> [u8; 32] {
    Sha256::digest(cert_der).into()
}

/// Device id: first 16 bytes of the cert fingerprint, hex. Binding the id to the cert means a
/// device cannot claim another's id without its private key.
pub fn device_id(fp: &[u8; 32]) -> String {
    hex::encode(&fp[..16])
}

/// Fingerprint of the certificate the remote side presented on `conn`.
pub fn peer_fingerprint(conn: &Connection) -> Result<[u8; 32]> {
    let ident = conn
        .peer_identity()
        .ok_or_else(|| Error::Protocol("peer presented no certificate".into()))?;
    let certs = ident
        .downcast::<Vec<CertificateDer<'static>>>()
        .map_err(|_| Error::Protocol("unexpected peer identity type".into()))?;
    let leaf = certs.first().ok_or_else(|| Error::Protocol("empty certificate chain".into()))?;
    Ok(fingerprint(leaf))
}

// ring keeps the build free of cmake/NASM (aws-lc-rs) on Windows and Android. rustls marks it
// deprecated only because it lacks post-quantum key exchange; revisit when moving to aws-lc-rs.
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn transport_config() -> Arc<quinn::TransportConfig> {
    let mut t = quinn::TransportConfig::default();
    t.keep_alive_interval(Some(KEEPALIVE));
    t.max_idle_timeout(Some(IDLE_TIMEOUT.try_into().expect("idle timeout fits VarInt")));
    Arc::new(t)
}

fn key_der(id: &Identity) -> PrivateKeyDer<'static> {
    PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(id.key_der.clone()))
}

/// Verifies the server certificate by fingerprint. `expected = None` is the pairing case:
/// any certificate is accepted at the TLS layer and pairing MACs authenticate it instead.
#[derive(Debug)]
struct PinnedServerVerifier {
    expected: Option<[u8; 32]>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PinnedServerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match self.expected {
            Some(fp) if fp != fingerprint(end_entity) => Err(rustls::Error::General(
                "peer certificate does not match pinned fingerprint".into(),
            )),
            _ => Ok(ServerCertVerified::assertion()),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// Requires a client certificate (proof of key possession) but defers trust to the node,
/// which checks the fingerprint against the paired-device store after `Hello`.
#[derive(Debug)]
struct RequireClientCert {
    provider: Arc<CryptoProvider>,
}

impl ClientCertVerifier for RequireClientCert {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

fn server_config(id: &Identity) -> Result<quinn::ServerConfig> {
    let provider = provider();
    let mut tls = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(Arc::new(RequireClientCert { provider }))
        .with_single_cert(vec![CertificateDer::from(id.cert_der.clone())], key_der(id))?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls)
        .map_err(|e| Error::Protocol(format!("quic server crypto: {e}")))?;
    let mut cfg = quinn::ServerConfig::with_crypto(Arc::new(crypto));
    cfg.transport_config(transport_config());
    Ok(cfg)
}

/// Client config for one dial, pinned to `expected` when the peer is already paired.
pub fn client_config(id: &Identity, expected: Option<[u8; 32]>) -> Result<quinn::ClientConfig> {
    let provider = provider();
    let mut tls = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedServerVerifier { expected, provider }))
        .with_client_auth_cert(vec![CertificateDer::from(id.cert_der.clone())], key_der(id))?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let crypto = quinn::crypto::rustls::QuicClientConfig::try_from(tls)
        .map_err(|e| Error::Protocol(format!("quic client crypto: {e}")))?;
    let mut cfg = quinn::ClientConfig::new(Arc::new(crypto));
    cfg.transport_config(transport_config());
    Ok(cfg)
}

/// Bind a QUIC endpoint that both accepts and dials.
pub fn bind(id: &Identity, addr: SocketAddr) -> Result<Endpoint> {
    Ok(Endpoint::server(server_config(id)?, addr)?)
}

pub async fn dial(ep: &Endpoint, id: &Identity, addr: SocketAddr, expected: Option<[u8; 32]>) -> Result<Connection> {
    let connecting = ep.connect_with(client_config(id, expected)?, addr, SERVER_NAME)?;
    Ok(tokio::time::timeout(Duration::from_secs(10), connecting)
        .await
        .map_err(|_| Error::Timeout)??)
}

fn codec() -> LengthDelimitedCodec {
    LengthDelimitedCodec::builder().max_frame_length(MAX_FRAME).new_codec()
}

pub fn framed(send: SendStream, recv: RecvStream) -> (FrameWriter, FrameReader) {
    (FramedWrite::new(send, codec()), FramedRead::new(recv, codec()))
}

pub fn encode(env: &Envelope) -> Bytes {
    let mut buf = BytesMut::with_capacity(env.encoded_len());
    env.encode(&mut buf).expect("BytesMut grows as needed");
    buf.freeze()
}

pub fn decode(frame: &[u8]) -> Result<Envelope> {
    Ok(Envelope::decode(frame)?)
}

pub async fn write_envelope(w: &mut FrameWriter, env: &Envelope) -> Result<()> {
    w.send(encode(env)).await?;
    Ok(())
}

/// Next envelope, or `None` when the peer closed the stream cleanly.
pub async fn read_envelope(r: &mut FrameReader) -> Result<Option<Envelope>> {
    match r.next().await {
        Some(frame) => Ok(Some(decode(&frame?)?)),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{envelope::Payload, ClipboardUpdate, Command, CommandKind, DeviceInfo, DeviceKind, Hello, Ping};

    #[test]
    fn envelope_roundtrip() {
        let cases = vec![
            Payload::Hello(Hello {
                device: Some(DeviceInfo {
                    id: "ab".into(),
                    name: "TV".into(),
                    kind: DeviceKind::Tv as i32,
                    capabilities: vec![7],
                    ..Default::default()
                }),
                protocol_version: 1,
            }),
            Payload::Ping(Ping { nonce: 9, sent_at_us: 123 }),
            Payload::Clipboard(ClipboardUpdate {
                text: "héllo 👋".into(),
                mime: "text/plain".into(),
                origin: "mac".into(),
                seq: 42,
                data: vec![],
            }),
            Payload::Command(Command {
                kind: CommandKind::ExtendToTv as i32,
                target_device: "tv".into(),
                args: [("display".to_string(), "2".to_string())].into(),
            }),
        ];
        for p in cases {
            let env = Envelope { id: 7, from: "me".into(), ts_ms: 1, payload: Some(p) };
            let back = decode(&encode(&env)).unwrap();
            assert_eq!(env, back);
        }
    }

    #[test]
    fn garbage_fails_to_decode() {
        assert!(decode(&[0xff, 0xff, 0xff]).is_err());
    }

    #[test]
    fn identity_and_fingerprint() {
        let id = generate_identity().unwrap();
        let fp = fingerprint(&id.cert_der);
        assert_eq!(device_id(&fp).len(), 32);
        assert_ne!(fp, fingerprint(&generate_identity().unwrap().cert_der));
    }
}
