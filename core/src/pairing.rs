//! 6-digit code pairing.
//!
//! Protocol (runs on the control stream of a not-yet-trusted QUIC connection; TLS still
//! encrypts it but neither side has verified the other's certificate yet):
//!
//! ```text
//! initiator (types code)                      responder (shows code)
//!   PairRequest{device, A = SPAKE2_a(code)}  ->
//!                                            <-  PairConfirm{device, B = SPAKE2_b(code), mac_r}
//!   verify mac_r
//!   PairConfirm{mac_i}                       ->  verify mac_i
//!   pin responder cert fp                        pin initiator cert fp
//! ```
//!
//! SPAKE2 turns the low-entropy code into a strong shared secret `K` without exposing the
//! code to offline guessing. From `K` we derive (HKDF-SHA256) a confirmation key and a pin
//! key. Each MAC covers the role plus *both certificate fingerprints as observed by that
//! side's TLS stack*, so an active MITM (who must terminate TLS with its own cert) produces
//! fingerprints that disagree and the MACs fail. On success each side stores the other's
//! fingerprint; from then on the TLS layer accepts only that exact certificate.

use std::time::{Duration, Instant};

use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand::Rng;
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};

use crate::error::{Error, Result};

pub const CODE_DIGITS: usize = 6;
/// How long an armed code stays valid.
pub const CODE_TTL: Duration = Duration::from_secs(300);
/// Pairing attempts (sessions started) allowed per armed code. Every SPAKE2 session gives an
/// attacker exactly one online guess, so attempts are counted when a session starts.
pub const MAX_ATTEMPTS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Initiator,
    Responder,
}

impl Role {
    fn label(self) -> &'static [u8] {
        match self {
            Role::Initiator => b"initiator",
            Role::Responder => b"responder",
        }
    }
}

/// Keys derived from a successful SPAKE2 exchange.
#[derive(Clone, PartialEq, Eq)]
pub struct PairingKeys {
    pub confirm: [u8; 32],
    pub pin: [u8; 32],
}

impl std::fmt::Debug for PairingKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairingKeys(..)")
    }
}

/// Fresh random 6-digit code, zero padded.
pub fn generate_code() -> String {
    format!("{:06}", rand::thread_rng().gen_range(0..1_000_000u32))
}

pub fn is_valid_code(code: &str) -> bool {
    code.len() == CODE_DIGITS && code.bytes().all(|b| b.is_ascii_digit())
}

/// In-flight SPAKE2 state for one side.
pub struct Exchange {
    state: Spake2<Ed25519Group>,
    pub role: Role,
}

impl Exchange {
    /// Start an exchange. `initiator_id`/`responder_id` are the device ids of the two sides,
    /// in that order regardless of which side is calling.
    pub fn start(role: Role, code: &str, initiator_id: &str, responder_id: &str) -> (Self, Vec<u8>) {
        let pw = Password::new(code.as_bytes());
        let a = Identity::new(initiator_id.as_bytes());
        let b = Identity::new(responder_id.as_bytes());
        let (state, msg) = match role {
            Role::Initiator => Spake2::<Ed25519Group>::start_a(&pw, &a, &b),
            Role::Responder => Spake2::<Ed25519Group>::start_b(&pw, &a, &b),
        };
        (Self { state, role }, msg)
    }

    /// Consume the peer's SPAKE2 message and derive the pairing keys.
    pub fn finish(self, peer_msg: &[u8]) -> Result<PairingKeys> {
        let k = self
            .state
            .finish(peer_msg)
            .map_err(|e| Error::Pairing(format!("spake2: {e:?}")))?;
        let hk = Hkdf::<Sha256>::new(Some(b"nexus/pair/v1"), &k);
        let mut confirm = [0u8; 32];
        let mut pin = [0u8; 32];
        hk.expand(b"nexus/confirm", &mut confirm).expect("32 bytes is a valid HKDF length");
        hk.expand(b"nexus/pin", &mut pin).expect("32 bytes is a valid HKDF length");
        Ok(PairingKeys { confirm, pin })
    }
}

/// MAC binding the shared key to the role and both certificate fingerprints.
pub fn confirm_mac(keys: &PairingKeys, role: Role, fp_initiator: &[u8; 32], fp_responder: &[u8; 32]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&keys.confirm).expect("hmac accepts any key length");
    mac.update(role.label());
    mac.update(fp_initiator);
    mac.update(fp_responder);
    mac.finalize().into_bytes().into()
}

/// Constant-time verification of a peer's confirmation MAC.
pub fn verify_mac(
    keys: &PairingKeys,
    role: Role,
    fp_initiator: &[u8; 32],
    fp_responder: &[u8; 32],
    tag: &[u8],
) -> Result<()> {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&keys.confirm).expect("hmac accepts any key length");
    mac.update(role.label());
    mac.update(fp_initiator);
    mac.update(fp_responder);
    mac.verify_slice(tag)
        .map_err(|_| Error::Pairing("confirmation MAC mismatch (wrong code or MITM)".into()))
}

/// The code this node is currently showing, with expiry and attempt limiting.
#[derive(Debug)]
pub struct ArmedCode {
    pub code: String,
    expires: Instant,
    attempts: u32,
}

impl ArmedCode {
    pub fn new() -> Self {
        Self { code: generate_code(), expires: Instant::now() + CODE_TTL, attempts: 0 }
    }

    pub fn is_live(&self) -> bool {
        Instant::now() < self.expires && self.attempts < MAX_ATTEMPTS
    }

    /// Consume one attempt. Returns the code if it was still usable for this attempt.
    pub fn take_attempt(&mut self) -> Option<String> {
        if !self.is_live() {
            return None;
        }
        self.attempts += 1;
        Some(self.code.clone())
    }
}

impl Default for ArmedCode {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FP_I: [u8; 32] = [1; 32];
    const FP_R: [u8; 32] = [2; 32];

    fn run(code_i: &str, code_r: &str) -> (PairingKeys, PairingKeys) {
        let (ei, msg_a) = Exchange::start(Role::Initiator, code_i, "dev-i", "dev-r");
        let (er, msg_b) = Exchange::start(Role::Responder, code_r, "dev-i", "dev-r");
        (ei.finish(&msg_b).unwrap(), er.finish(&msg_a).unwrap())
    }

    #[test]
    fn both_sides_derive_same_keys() {
        let (ki, kr) = run("482913", "482913");
        assert_eq!(ki, kr);
        assert_ne!(ki.confirm, ki.pin);
        // Full confirmation round as the node runs it.
        let mac_r = confirm_mac(&kr, Role::Responder, &FP_I, &FP_R);
        verify_mac(&ki, Role::Responder, &FP_I, &FP_R, &mac_r).unwrap();
        let mac_i = confirm_mac(&ki, Role::Initiator, &FP_I, &FP_R);
        verify_mac(&kr, Role::Initiator, &FP_I, &FP_R, &mac_i).unwrap();
        // Role separation: a reflected MAC must not verify.
        assert!(verify_mac(&kr, Role::Initiator, &FP_I, &FP_R, &mac_r).is_err());
    }

    #[test]
    fn wrong_code_fails_confirmation() {
        let (ki, kr) = run("111111", "222222");
        assert_ne!(ki, kr);
        let mac_r = confirm_mac(&kr, Role::Responder, &FP_I, &FP_R);
        assert!(verify_mac(&ki, Role::Responder, &FP_I, &FP_R, &mac_r).is_err());
    }

    #[test]
    fn mitm_fingerprint_mismatch_fails() {
        let (ki, kr) = run("777777", "777777");
        // Responder saw an attacker's cert instead of the initiator's.
        let mac_r = confirm_mac(&kr, Role::Responder, &[9; 32], &FP_R);
        assert!(verify_mac(&ki, Role::Responder, &FP_I, &FP_R, &mac_r).is_err());
    }

    #[test]
    fn codes_are_six_digits_and_burn_after_max_attempts() {
        for _ in 0..100 {
            assert!(is_valid_code(&generate_code()));
        }
        assert!(!is_valid_code("12345a"));
        let mut armed = ArmedCode::new();
        assert!(armed.is_live());
        for _ in 0..MAX_ATTEMPTS {
            assert_eq!(armed.take_attempt().as_deref(), Some(armed.code.as_str()));
        }
        assert!(armed.take_attempt().is_none());
        assert!(!armed.is_live());
    }
}
