use thiserror::Error;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("store: {0}")]
    Store(#[from] rusqlite::Error),
    #[error("tls: {0}")]
    Tls(#[from] rustls::Error),
    #[error("certificate generation: {0}")]
    Cert(#[from] rcgen::Error),
    #[error("quic connect: {0}")]
    Connect(#[from] quinn::ConnectError),
    #[error("quic connection: {0}")]
    Connection(#[from] quinn::ConnectionError),
    #[error("protobuf decode: {0}")]
    Decode(#[from] prost::DecodeError),
    #[error("discovery: {0}")]
    Discovery(String),
    #[error("pairing failed: {0}")]
    Pairing(String),
    #[error("peer {0} is not connected")]
    NotConnected(String),
    #[error("peer {0} is not paired")]
    NotPaired(String),
    #[error("unknown peer {0}")]
    UnknownPeer(String),
    #[error("protocol violation: {0}")]
    Protocol(String),
    #[error("timed out")]
    Timeout,
    #[error("node is shutting down")]
    Closed,
    #[error("clipboard: {0}")]
    Clipboard(String),
}

impl From<mdns_sd::Error> for Error {
    fn from(e: mdns_sd::Error) -> Self {
        Error::Discovery(e.to_string())
    }
}
