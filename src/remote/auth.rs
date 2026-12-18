//! Challenges, signatures, pairing codes, the attempt limit and WebAuthn
//! (SPEC 29).

use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{
    ECDSA_P256_SHA256_ASN1, ECDSA_P256_SHA256_FIXED, UnparsedPublicKey, VerificationAlgorithm,
};

pub const NONCE_BYTES: usize = 32;
pub const CODE_LEN: usize = 10;
pub const CODE_TTL: Duration = Duration::from_secs(120);
pub const CODE_ATTEMPTS: u32 = 5;
/// Failures in [`LIMIT_WINDOW`] that start a [`LIMIT_BLOCK`].
pub const LIMIT_FAILURES: usize = 10;
pub const LIMIT_WINDOW: Duration = Duration::from_secs(60);
pub const LIMIT_BLOCK: Duration = Duration::from_secs(300);
/// How long after an unlocked connection ends a device may skip the lock.
pub const UNLOCK_GRACE: Duration = Duration::from_secs(300);

const CROCKFORD: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// authenticatorData flags: user present and user verified.
const FLAG_UP: u8 = 0x01;
const FLAG_UV: u8 = 0x04;

/// `N` random bytes. `None` if the system gives none.
pub fn random<const N: usize>() -> Option<[u8; N]> {
    let mut out = [0u8; N];
    SystemRandom::new().fill(&mut out).ok()?;
    Some(out)
}

/// `d_` + 32 hex.
pub fn device_id() -> Option<String> {
    let bytes = random::<16>()?;
    Some(
        bytes
            .iter()
            .fold(String::from("d_"), |s, b| s + &format!("{b:02x}")),
    )
}

/// The text a device signs on every connection.
pub fn auth_text(host: &str, nonce: &str, device_id: &str) -> String {
    format!("xlr8-remote-v1|auth|{host}|{nonce}|{device_id}")
}

fn verify(
    algorithm: &'static dyn VerificationAlgorithm,
    public_key: &str,
    message: &[u8],
    signature: &[u8],
) -> bool {
    STANDARD.decode(public_key).is_ok_and(|key| {
        UnparsedPublicKey::new(algorithm, key)
            .verify(message, signature)
            .is_ok()
    })
}

/// Whether `public_key` (base64) looks like an uncompressed P-256 point.
pub fn is_public_key(public_key: &str) -> bool {
    STANDARD
        .decode(public_key)
        .is_ok_and(|k| k.len() == 65 && k[0] == 4)
}

/// A WebCrypto signature (`r || s`, base64) over `text`.
pub fn verify_auth(public_key: &str, text: &str, signature: &str) -> bool {
    STANDARD
        .decode(signature)
        .is_ok_and(|sig| verify(&ECDSA_P256_SHA256_FIXED, public_key, text.as_bytes(), &sig))
}

/// A new pairing code, without the dash shown to the user.
pub fn new_code() -> Option<String> {
    let bytes = random::<CODE_LEN>()?;
    Some(
        bytes
            .iter()
            .map(|b| char::from(CROCKFORD[usize::from(b & 31)]))
            .collect(),
    )
}

/// What the user typed, in the code's alphabet.
pub fn normalize_code(input: &str) -> String {
    input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect()
}

/// The open pairing offer: one code, single use.
#[derive(Debug, Clone)]
pub struct Pairing {
    pub code: String,
    pub expires: Instant,
    failures: u32,
}

impl Pairing {
    pub fn new(code: String, now: Instant) -> Self {
        Self {
            code,
            expires: now + CODE_TTL,
            failures: 0,
        }
    }

    pub fn alive(&self, now: Instant) -> bool {
        now < self.expires && self.failures < CODE_ATTEMPTS
    }

    /// Consumes the offer on the right code; counts a wrong one.
    pub fn redeem(offer: &mut Option<Self>, input: &str, now: Instant) -> bool {
        let Some(pairing) = offer.as_mut() else {
            return false;
        };
        if !pairing.alive(now) {
            *offer = None;
            return false;
        }
        let input = normalize_code(input);
        // Constant time over the code's length.
        let differs = input.len() != pairing.code.len()
            || input
                .bytes()
                .zip(pairing.code.bytes())
                .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                != 0;
        if differs {
            pairing.failures += 1;
            if !pairing.alive(now) {
                *offer = None;
            }
            return false;
        }
        *offer = None;
        true
    }
}

/// Failed authentications and codes, across connections.
#[derive(Debug, Default)]
pub struct RateLimiter {
    failures: Vec<Instant>,
    blocked_until: Option<Instant>,
}

impl RateLimiter {
    pub fn blocked(&self, now: Instant) -> bool {
        self.blocked_until.is_some_and(|until| now < until)
    }

    pub fn fail(&mut self, now: Instant) {
        self.failures
            .retain(|&at| now.saturating_duration_since(at) < LIMIT_WINDOW);
        self.failures.push(now);
        if self.failures.len() >= LIMIT_FAILURES {
            self.blocked_until = Some(now + LIMIT_BLOCK);
            self.failures.clear();
        }
    }
}

/// What a WebAuthn assertion must match.
pub struct Expected<'a> {
    /// The lock credential's public key (base64 point).
    pub public_key: &'a str,
    /// The challenge sent, base64url without padding.
    pub challenge: &'a str,
    pub origin: &'a str,
}

/// Verifies `navigator.credentials.get()`: all three parts in base64.
pub fn verify_assertion(
    expected: &Expected,
    authenticator_data: &str,
    client_data_json: &str,
    signature: &str,
) -> Result<(), &'static str> {
    let decode = |s: &str| STANDARD.decode(s).map_err(|_| "bad encoding");
    let auth_data = decode(authenticator_data)?;
    let client_data = decode(client_data_json)?;
    let signature = decode(signature)?;
    let json: serde_json::Value =
        serde_json::from_slice(&client_data).map_err(|_| "bad client data")?;
    let field = |name: &str| json.get(name).and_then(serde_json::Value::as_str);
    if field("type") != Some("webauthn.get") {
        return Err("wrong type");
    }
    if field("challenge") != Some(expected.challenge) {
        return Err("wrong challenge");
    }
    if field("origin") != Some(expected.origin) {
        return Err("wrong origin");
    }
    let rp_id = expected
        .origin
        .split_once("://")
        .map_or(expected.origin, |(_, host)| host)
        .split(':')
        .next()
        .unwrap_or_default();
    let rp_hash = ring::digest::digest(&ring::digest::SHA256, rp_id.as_bytes());
    if auth_data.len() < 37 || auth_data[..32] != *rp_hash.as_ref() {
        return Err("wrong relying party");
    }
    if auth_data[32] & (FLAG_UP | FLAG_UV) != FLAG_UP | FLAG_UV {
        return Err("user not verified");
    }
    let mut signed = auth_data;
    signed.extend_from_slice(ring::digest::digest(&ring::digest::SHA256, &client_data).as_ref());
    if verify(
        &ECDSA_P256_SHA256_ASN1,
        expected.public_key,
        &signed,
        &signature,
    ) {
        Ok(())
    } else {
        Err("bad signature")
    }
}

/// A WebAuthn challenge as the browser echoes it.
pub fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ring::signature::{
        ECDSA_P256_SHA256_ASN1_SIGNING, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair,
        EcdsaSigningAlgorithm, KeyPair,
    };

    /// A device key as the PWA would hold it.
    pub(crate) struct TestKey(EcdsaKeyPair);

    impl TestKey {
        pub(crate) fn new(alg: &'static EcdsaSigningAlgorithm) -> Self {
            let rng = SystemRandom::new();
            let doc = EcdsaKeyPair::generate_pkcs8(alg, &rng).unwrap();
            Self(EcdsaKeyPair::from_pkcs8(alg, doc.as_ref(), &rng).unwrap())
        }

        pub(crate) fn device() -> Self {
            Self::new(&ECDSA_P256_SHA256_FIXED_SIGNING)
        }

        pub(crate) fn public(&self) -> String {
            STANDARD.encode(self.0.public_key().as_ref())
        }

        pub(crate) fn sign(&self, message: &[u8]) -> String {
            STANDARD.encode(self.0.sign(&SystemRandom::new(), message).unwrap().as_ref())
        }
    }

    #[test]
    fn signature_is_bound_to_host_and_nonce() {
        let key = TestKey::device();
        let public = key.public();
        assert!(is_public_key(&public));
        let sig = key.sign(auth_text("pc:8443", "n1", "d_1").as_bytes());
        assert!(verify_auth(
            &public,
            &auth_text("pc:8443", "n1", "d_1"),
            &sig
        ));
        for other in [
            auth_text("evil:8443", "n1", "d_1"),
            auth_text("pc:8443", "n2", "d_1"),
            auth_text("pc:8443", "n1", "d_2"),
        ] {
            assert!(!verify_auth(&public, &other, &sig), "{other}");
        }
    }

    #[test]
    fn codes_are_single_use_expire_and_lock_after_five_tries() {
        let now = Instant::now();
        let code = new_code().unwrap();
        assert_eq!(code.len(), CODE_LEN);
        let mut offer = Some(Pairing::new(code.clone(), now));
        let typed = format!("{}-{}", &code[..5], code[5..].to_lowercase());
        assert!(Pairing::redeem(&mut offer, &typed, now));
        assert!(!Pairing::redeem(&mut offer, &code, now));

        let mut offer = Some(Pairing::new(code.clone(), now));
        assert!(!Pairing::redeem(&mut offer, &code, now + CODE_TTL));
        assert!(offer.is_none());

        let mut offer = Some(Pairing::new(code.clone(), now));
        for _ in 0..CODE_ATTEMPTS {
            assert!(!Pairing::redeem(&mut offer, "0000000000", now));
        }
        assert!(!Pairing::redeem(&mut offer, &code, now));
    }

    #[test]
    fn ten_failures_in_a_minute_block_for_five() {
        let now = Instant::now();
        let mut limiter = RateLimiter::default();
        for _ in 0..LIMIT_FAILURES - 1 {
            limiter.fail(now);
        }
        assert!(!limiter.blocked(now));
        limiter.fail(now);
        assert!(limiter.blocked(now + LIMIT_BLOCK - Duration::from_secs(1)));
        assert!(!limiter.blocked(now + LIMIT_BLOCK));

        let mut slow = RateLimiter::default();
        for n in 0..LIMIT_FAILURES as u32 * 2 {
            slow.fail(now + Duration::from_secs(10) * n);
        }
        assert!(!slow.blocked(now + Duration::from_secs(200)));
    }

    /// An assertion as an authenticator would make it.
    fn assertion(
        key: &TestKey,
        kind: &str,
        challenge: &str,
        origin: &str,
        flags: u8,
    ) -> [String; 3] {
        let client =
            format!(r#"{{"type":"{kind}","challenge":"{challenge}","origin":"{origin}"}}"#);
        let mut auth = ring::digest::digest(&ring::digest::SHA256, b"example.com")
            .as_ref()
            .to_vec();
        auth.push(flags);
        auth.extend_from_slice(&[0; 4]);
        let mut signed = auth.clone();
        signed.extend_from_slice(
            ring::digest::digest(&ring::digest::SHA256, client.as_bytes()).as_ref(),
        );
        [
            STANDARD.encode(auth),
            STANDARD.encode(client),
            key.sign(&signed),
        ]
    }

    #[test]
    fn webauthn_assertions() {
        let key = TestKey::new(&ECDSA_P256_SHA256_ASN1_SIGNING);
        let public = key.public();
        let expected = Expected {
            public_key: &public,
            challenge: "abc",
            origin: "https://example.com",
        };
        let check =
            |parts: [String; 3]| verify_assertion(&expected, &parts[0], &parts[1], &parts[2]);
        let good = |c, o, f| assertion(&key, "webauthn.get", c, o, f);
        assert_eq!(check(good("abc", "https://example.com", 5)), Ok(()));
        assert_eq!(
            check(good("xyz", "https://example.com", 5)),
            Err("wrong challenge")
        );
        assert_eq!(
            check(good("abc", "https://evil.com", 5)),
            Err("wrong origin")
        );
        assert_eq!(
            check(good("abc", "https://example.com", 1)),
            Err("user not verified")
        );
        assert_eq!(
            check(assertion(
                &key,
                "webauthn.create",
                "abc",
                "https://example.com",
                5
            )),
            Err("wrong type")
        );
        let other = TestKey::new(&ECDSA_P256_SHA256_ASN1_SIGNING);
        assert_eq!(
            check(assertion(
                &other,
                "webauthn.get",
                "abc",
                "https://example.com",
                5
            )),
            Err("bad signature")
        );
    }
}
