//! SQLite persistence: this node's identity (certificate + key) and paired devices.

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::Result;
use crate::proto::DeviceKind;

/// A device we completed pairing with. Its certificate fingerprint is pinned: future
/// connections from/to it must present exactly this certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    /// SHA-256 of the peer's certificate DER.
    pub fingerprint: [u8; 32],
    /// Pairing key derived from SPAKE2 (HKDF "nexus/pin"); reserved for re-auth/rotation.
    pub pin_key: [u8; 32],
    pub paired_at_ms: u64,
    pub last_addr: Option<String>,
}

/// Persistent identity: a self-signed certificate and its PKCS#8 key.
#[derive(Debug, Clone)]
pub struct Identity {
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
}

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS identity (
                 slot INTEGER PRIMARY KEY CHECK (slot = 0),
                 cert_der BLOB NOT NULL,
                 key_der BLOB NOT NULL);
             CREATE TABLE IF NOT EXISTS peers (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 kind INTEGER NOT NULL,
                 fingerprint BLOB NOT NULL,
                 pin_key BLOB NOT NULL,
                 paired_at_ms INTEGER NOT NULL,
                 last_addr TEXT);",
        )?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn identity(&self) -> Result<Option<Identity>> {
        Ok(self
            .db()
            .query_row("SELECT cert_der, key_der FROM identity WHERE slot = 0", [], |r| {
                Ok(Identity { cert_der: r.get(0)?, key_der: r.get(1)? })
            })
            .optional()?)
    }

    pub fn save_identity(&self, id: &Identity) -> Result<()> {
        self.db().execute(
            "INSERT OR REPLACE INTO identity (slot, cert_der, key_der) VALUES (0, ?1, ?2)",
            params![id.cert_der, id.key_der],
        )?;
        Ok(())
    }

    pub fn upsert_peer(&self, p: &PairedDevice) -> Result<()> {
        self.db().execute(
            "INSERT OR REPLACE INTO peers (id, name, kind, fingerprint, pin_key, paired_at_ms, last_addr)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                p.id,
                p.name,
                p.kind as i32,
                &p.fingerprint[..],
                &p.pin_key[..],
                p.paired_at_ms as i64,
                p.last_addr
            ],
        )?;
        Ok(())
    }

    pub fn set_last_addr(&self, id: &str, addr: &str) -> Result<()> {
        self.db()
            .execute("UPDATE peers SET last_addr = ?2 WHERE id = ?1", params![id, addr])?;
        Ok(())
    }

    pub fn peer(&self, id: &str) -> Result<Option<PairedDevice>> {
        let db = self.db();
        let mut stmt = db.prepare(
            "SELECT id, name, kind, fingerprint, pin_key, paired_at_ms, last_addr FROM peers WHERE id = ?1",
        )?;
        Ok(stmt.query_row([id], row_to_peer).optional()?)
    }

    pub fn peers(&self) -> Result<Vec<PairedDevice>> {
        let db = self.db();
        let mut stmt = db.prepare(
            "SELECT id, name, kind, fingerprint, pin_key, paired_at_ms, last_addr FROM peers ORDER BY name",
        )?;
        let rows = stmt.query_map([], row_to_peer)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn remove_peer(&self, id: &str) -> Result<bool> {
        Ok(self.db().execute("DELETE FROM peers WHERE id = ?1", [id])? > 0)
    }
}

fn blob32(v: Vec<u8>) -> [u8; 32] {
    let mut out = [0u8; 32];
    let n = v.len().min(32);
    out[..n].copy_from_slice(&v[..n]);
    out
}

fn row_to_peer(r: &rusqlite::Row<'_>) -> rusqlite::Result<PairedDevice> {
    Ok(PairedDevice {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: DeviceKind::try_from(r.get::<_, i32>(2)?).unwrap_or(DeviceKind::Unspecified),
        fingerprint: blob32(r.get(3)?),
        pin_key: blob32(r.get(4)?),
        paired_at_ms: r.get::<_, i64>(5)? as u64,
        last_addr: r.get(6)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_roundtrip() {
        let s = Store::in_memory().unwrap();
        let p = PairedDevice {
            id: "abc".into(),
            name: "Pixel".into(),
            kind: DeviceKind::Phone,
            fingerprint: [7; 32],
            pin_key: [9; 32],
            paired_at_ms: 42,
            last_addr: None,
        };
        s.upsert_peer(&p).unwrap();
        s.set_last_addr("abc", "10.0.0.2:4000").unwrap();
        let got = s.peer("abc").unwrap().unwrap();
        assert_eq!(got.fingerprint, [7; 32]);
        assert_eq!(got.kind, DeviceKind::Phone);
        assert_eq!(got.last_addr.as_deref(), Some("10.0.0.2:4000"));
        assert_eq!(s.peers().unwrap().len(), 1);
        assert!(s.remove_peer("abc").unwrap());
    }
}
