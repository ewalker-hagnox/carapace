//! Minisign signatures, the format of the update signatures: an Ed25519 signature of the file
//! (of its BLAKE2b-512 hash for the `ED` algorithm), then a global signature binding the
//! trusted comment to it. The trusted comment must name the announced version, so a forged
//! manifest cannot pair a new version number with an older signed package.

use blake2::{Blake2b512, Digest};
use data_encoding::BASE64;
use ed25519_dalek::{Signature, VerifyingKey};

use super::UpdateError;

const UNTRUSTED: &str = "untrusted comment:";
const TRUSTED: &str = "trusted comment: ";
/// Bounds what is decoded from the manifest before anything is checked.
const MAX_TEXT: usize = 4096;

pub struct PublicKey {
    id: [u8; 8],
    key: VerifyingKey,
}

/// The key and signature texts travel base64-encoded, as the release tooling writes them.
fn decoded_text(b64: &str) -> Option<String> {
    let b64 = b64.trim();
    if b64.is_empty() || b64.len() > MAX_TEXT {
        return None;
    }
    String::from_utf8(BASE64.decode(b64.as_bytes()).ok()?).ok()
}

fn payload(line: &str) -> Option<Vec<u8>> {
    BASE64.decode(line.trim().as_bytes()).ok()
}

impl PublicKey {
    /// `b64` is the base64 of the two-line minisign public key file.
    pub fn parse(b64: &str) -> Option<Self> {
        let text = decoded_text(b64)?;
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        if !lines.next()?.starts_with(UNTRUSTED) {
            return None;
        }
        let raw = payload(lines.next()?)?;
        if raw.len() != 42 || &raw[..2] != b"Ed" {
            return None;
        }
        let key = VerifyingKey::from_bytes(raw[10..42].try_into().ok()?).ok()?;
        Some(Self {
            id: raw[2..10].try_into().ok()?,
            key,
        })
    }
}

/// Checks `data` against `signature` (the base64 of the four-line minisign signature file) and
/// requires `version:<version>` and `file:<file>` among the trusted comment's fields, so a
/// signed package cannot be served for another version or another platform.
pub fn verify(
    key: &PublicKey,
    signature: &str,
    data: &[u8],
    version: &str,
    file: &str,
) -> Result<(), UpdateError> {
    let bad = || UpdateError::Signature;
    let text = decoded_text(signature).ok_or_else(bad)?;
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    if !lines.next().ok_or_else(bad)?.starts_with(UNTRUSTED) {
        return Err(bad());
    }
    let raw = payload(lines.next().ok_or_else(bad)?).ok_or_else(bad)?;
    let trusted = lines
        .next()
        .and_then(|l| l.strip_prefix(TRUSTED))
        .ok_or_else(bad)?;
    let global = payload(lines.next().ok_or_else(bad)?).ok_or_else(bad)?;
    if raw.len() != 74 || raw[2..10] != key.id {
        return Err(bad());
    }
    let prehashed = match &raw[..2] {
        b"ED" => true,
        b"Ed" => false,
        _ => return Err(bad()),
    };
    let sig = Signature::from_slice(&raw[10..74]).map_err(|_| bad())?;
    let checked = if prehashed {
        key.key
            .verify_strict(&Blake2b512::digest(data), &sig)
            .is_ok()
    } else {
        key.key.verify_strict(data, &sig).is_ok()
    };
    if !checked {
        return Err(bad());
    }
    let global = Signature::from_slice(&global).map_err(|_| bad())?;
    let mut bound = raw[10..74].to_vec();
    bound.extend_from_slice(trusted.as_bytes());
    key.key.verify_strict(&bound, &global).map_err(|_| bad())?;
    let fields: Vec<&str> = trusted.split(['\t', ' ']).collect();
    for wanted in [format!("version:{version}"), format!("file:{file}")] {
        if !fields.contains(&wanted.as_str()) {
            return Err(bad());
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    pub const ID: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

    pub fn signing(seed: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed; 32])
    }

    pub fn public_b64(key: &SigningKey) -> String {
        let mut raw = b"Ed".to_vec();
        raw.extend_from_slice(&ID);
        raw.extend_from_slice(key.verifying_key().as_bytes());
        let text = format!(
            "untrusted comment: minisign public key\n{}\n",
            BASE64.encode(&raw)
        );
        BASE64.encode(text.as_bytes())
    }

    pub fn sign_b64(key: &SigningKey, data: &[u8], trusted: &str) -> String {
        let sig = key.sign(&Blake2b512::digest(data));
        let mut raw = b"ED".to_vec();
        raw.extend_from_slice(&ID);
        raw.extend_from_slice(&sig.to_bytes());
        let mut bound = sig.to_bytes().to_vec();
        bound.extend_from_slice(trusted.as_bytes());
        let global = key.sign(&bound);
        let text = format!(
            "untrusted comment: signature\n{}\ntrusted comment: {trusted}\n{}\n",
            BASE64.encode(&raw),
            BASE64.encode(&global.to_bytes())
        );
        BASE64.encode(text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    const TRUSTED_OK: &str = "timestamp:1700000000\tfile:carapace\tversion:1.2.3";

    #[test]
    fn a_good_signature_with_the_version_passes() {
        let k = signing(7);
        let key = PublicKey::parse(&public_b64(&k)).unwrap();
        let sig = sign_b64(&k, b"package", TRUSTED_OK);
        assert_eq!(verify(&key, &sig, b"package", "1.2.3", "carapace"), Ok(()));
    }

    #[test]
    fn anything_else_is_refused() {
        let k = signing(7);
        let key = PublicKey::parse(&public_b64(&k)).unwrap();
        let sig = sign_b64(&k, b"package", TRUSTED_OK);
        assert_eq!(
            verify(&key, &sig, b"packagf", "1.2.3", "carapace"),
            Err(UpdateError::Signature)
        );
        assert_eq!(
            verify(&key, &sig, b"package", "1.2.4", "carapace"),
            Err(UpdateError::Signature),
            "an older package signed for another version"
        );
        let other = sign_b64(&signing(8), b"package", TRUSTED_OK);
        assert_eq!(
            verify(&key, &other, b"package", "1.2.3", "carapace"),
            Err(UpdateError::Signature)
        );
        let unversioned = sign_b64(&k, b"package", "timestamp:1700000000");
        assert_eq!(
            verify(&key, &unversioned, b"package", "1.2.3", "carapace"),
            Err(UpdateError::Signature)
        );
        // A trusted comment edited after signing breaks the global signature.
        let text = String::from_utf8(BASE64.decode(sig.as_bytes()).unwrap()).unwrap();
        let forged = text.replace("version:1.2.3", "version:9.9.9");
        let forged = BASE64.encode(forged.as_bytes());
        assert_eq!(
            verify(&key, &forged, b"package", "9.9.9", "carapace"),
            Err(UpdateError::Signature)
        );
        assert_eq!(
            verify(&key, &sig, b"package", "1.2.3", "carapace-linux-x64"),
            Err(UpdateError::Signature),
            "a package signed for another platform"
        );
        for junk in ["", "!!", "aGVsbG8="] {
            assert_eq!(
                verify(&key, junk, b"package", "1.2.3", "carapace"),
                Err(UpdateError::Signature)
            );
        }
    }

    #[test]
    fn the_shipped_key_parses() {
        assert!(PublicKey::parse(super::super::native::PUBLIC_KEY).is_some());
        assert!(PublicKey::parse("bm9wZQ==").is_none());
    }
}
