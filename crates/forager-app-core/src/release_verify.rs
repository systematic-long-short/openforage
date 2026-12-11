//! Detached Ed25519 release-manifest verification and archive integrity checks.
//!
//! Enforces cryptographic manifest verification across all 3 desktop OSes (closing
//! the Linux `AppImage` signature gap) before any update payload is unpacked or swapped.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use forager_types::Failure;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Canonical format string for signed Forager desktop + CLI release manifests.
pub const MANIFEST_FORMAT: &str = "openforage-forager-releases/1";

/// Domain-separation prefix prepended to manifest bytes prior to Ed25519 signing/verification.
pub const MANIFEST_DOMAIN: &[u8] = b"openforage:forager-releases:v1\0";

/// Environment variable allowing test harnesses or private dev rings to override the verifying key.
pub const RELEASE_PUBLIC_KEY_VAR: &str = "FORAGER_RELEASE_PUBLIC_KEY";

/// Production Ed25519 verifying key for Forager releases (URL-safe base64, no padding).
pub const DEFAULT_RELEASE_PUBLIC_KEY_B64: &str = "cIuav8WVgKXUMnoGNULjfotXv6IkfOdmSXmseX7R4vQ";

/// Signed artifact entry inside a release manifest.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManifestArtifact {
    pub filename: String,
    pub sha256: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

/// Signed Forager release manifest covering CLI archives and Electron desktop bundles.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub format: String,
    pub version: String,
    pub commit: String,
    pub published_at: String,
    pub artifacts: BTreeMap<String, ManifestArtifact>,
}

/// Resolves the active Ed25519 verifying key (`FORAGER_RELEASE_PUBLIC_KEY` or built-in default).
///
/// # Errors
///
/// Returns a [`Failure`] when the configured key cannot be decoded into a valid Ed25519 verifying key.
pub fn resolve_verifying_key() -> Result<VerifyingKey, Failure> {
    let raw = std::env::var(RELEASE_PUBLIC_KEY_VAR)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_RELEASE_PUBLIC_KEY_B64.to_owned());
    decode_verifying_key(&raw)
}

/// Decodes a URL-safe base64 (or standard base64) 32-byte Ed25519 verifying key.
///
/// # Errors
///
/// Returns a [`Failure`] when the input is not a valid 32-byte Ed25519 key.
pub fn decode_verifying_key(encoded: &str) -> Result<VerifyingKey, Failure> {
    let trimmed = encoded.trim().trim_end_matches('=');
    let bytes = URL_SAFE_NO_PAD
        .decode(trimmed)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(trimmed))
        .map_err(|err| Failure::new("needs_action", &format!("invalid Ed25519 public key encoding: {err}")))?;
    let array: [u8; 32] = bytes
        .try_into()
        .map_err(|_| Failure::new("needs_action", "Ed25519 public key must be 32 bytes"))?;
    VerifyingKey::from_bytes(&array)
        .map_err(|err| Failure::new("needs_action", &format!("invalid Ed25519 public key: {err}")))
}

/// Verifies a detached Ed25519 signature over `MANIFEST_DOMAIN || manifest_bytes` and parses the manifest.
///
/// # Errors
///
/// Returns a [`Failure`] on signature mismatch, malformed signature, unknown manifest format,
/// or malformed SHA-256 entries.
pub fn verify_signed_manifest(
    manifest_bytes: &[u8],
    signature_b64: &str,
    verifying_key: &VerifyingKey,
) -> Result<ReleaseManifest, Failure> {
    let trimmed = signature_b64.trim().trim_end_matches('=');
    let sig_bytes = URL_SAFE_NO_PAD
        .decode(trimmed)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(trimmed))
        .map_err(|err| {
            Failure::new(
                "needs_action",
                &format!("release manifest signature is not valid base64: {err}"),
            )
        })?;
    let sig_array: [u8; 64] = sig_bytes.try_into().map_err(|_| {
        Failure::new(
            "needs_action",
            "release manifest Ed25519 signature must be exactly 64 bytes",
        )
    })?;
    let signature = Signature::from_bytes(&sig_array);
    let mut signed_payload = Vec::with_capacity(MANIFEST_DOMAIN.len() + manifest_bytes.len());
    signed_payload.extend_from_slice(MANIFEST_DOMAIN);
    signed_payload.extend_from_slice(manifest_bytes);
    verifying_key
        .verify(&signed_payload, &signature)
        .map_err(|_| {
            Failure::new(
                "needs_action",
                "release manifest Ed25519 signature verification failed; refusing untrusted update",
            )
        })?;
    let manifest: ReleaseManifest = serde_json::from_slice(manifest_bytes).map_err(|err| {
        Failure::new(
            "needs_action",
            &format!("verified release manifest is not valid JSON: {err}"),
        )
    })?;
    if manifest.format != MANIFEST_FORMAT {
        return Err(Failure::new(
            "needs_action",
            &format!(
                "unsupported release manifest format {} (expected {MANIFEST_FORMAT})",
                manifest.format
            ),
        ));
    }
    for (target, art) in &manifest.artifacts {
        if art.sha256.len() != 64 || !art.sha256.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(Failure::new(
                "needs_action",
                &format!("manifest artifact {target} has an invalid SHA-256 digest"),
            ));
        }
    }
    Ok(manifest)
}

/// Computes lowercase hex SHA-256 for `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Verifies downloaded payload bytes against a signed manifest artifact entry.
///
/// # Errors
///
/// Returns a [`Failure`] when the byte length or SHA-256 digest does not match.
pub fn verify_artifact_bytes(
    bytes: &[u8],
    artifact: &ManifestArtifact,
) -> Result<(), Failure> {
    let actual_len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual_len != artifact.size_bytes {
        return Err(Failure::new(
            "needs_action",
            &format!(
                "artifact {} size mismatch: expected {} bytes, got {} bytes",
                artifact.filename, artifact.size_bytes, actual_len
            ),
        ));
    }
    let actual_hash = sha256_hex(bytes);
    if !actual_hash.eq_ignore_ascii_case(&artifact.sha256) {
        return Err(Failure::new(
            "needs_action",
            &format!(
                "artifact {} SHA-256 mismatch: expected {}, got {}",
                artifact.filename, artifact.sha256, actual_hash
            ),
        ));
    }
    Ok(())
}

/// Canonical target key for the current OS/architecture (`macos-arm64`, `linux-x86_64`, etc.).
#[must_use]
pub fn current_target_key() -> String {
    let os = std::env::consts::OS;
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    };
    format!("{os}-{arch}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn signed_manifest_verifies_and_rejects_one_byte_tamper() {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let verifying = signing.verifying_key();
        let payload = b"real-archive-bytes";
        let manifest = serde_json::json!({
            "format": MANIFEST_FORMAT,
            "version": "1.1.0",
            "commit": "abcdef1234567890",
            "published_at": "2026-12-10T00:00:00Z",
            "artifacts": {
                "linux-x86_64": {
                    "filename": "forager-linux-x86_64.tar.gz",
                    "sha256": sha256_hex(payload),
                    "size_bytes": payload.len()
                }
            }
        });
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap_or_default();
        let mut msg = Vec::from(MANIFEST_DOMAIN);
        msg.extend_from_slice(&manifest_bytes);
        let sig = signing.sign(&msg);
        let sig_b64 = URL_SAFE_NO_PAD.encode(sig.to_bytes());

        let parsed = verify_signed_manifest(&manifest_bytes, &sig_b64, &verifying);
        assert!(parsed.is_ok());
        if let Ok(parsed_manifest) = parsed {
            let art = parsed_manifest.artifacts.get("linux-x86_64");
            assert!(art.is_some());
            if let Some(a) = art {
                assert!(verify_artifact_bytes(payload, a).is_ok());
                let mut tampered_payload = payload.to_vec();
                tampered_payload[0] ^= 0x01;
                assert!(verify_artifact_bytes(&tampered_payload, a).is_err());
            }
        }

        let mut tampered_manifest = manifest_bytes;
        tampered_manifest[10] ^= 0x01;
        assert!(verify_signed_manifest(&tampered_manifest, &sig_b64, &verifying).is_err());

        let mut sig_raw = sig.to_bytes();
        sig_raw[0] ^= 0x01;
        let bad_sig_b64 = URL_SAFE_NO_PAD.encode(sig_raw);
        assert!(verify_signed_manifest(&serde_json::to_vec(&manifest).unwrap_or_default(), &bad_sig_b64, &verifying).is_err());
    }

    #[test]
    fn wrong_key_and_malformed_inputs_refused() {
        let mut seed_primary = [7u8; 32];
        seed_primary[0] = 42;
        let mut seed_other = [9u8; 32];
        seed_other[0] = 99;
        let signer_primary = ed25519_dalek::SigningKey::from_bytes(&seed_primary);
        let signer_other = ed25519_dalek::SigningKey::from_bytes(&seed_other);
        let primary_vk = signer_primary.verifying_key();
        let other_vk = signer_other.verifying_key();
        let payload = br#"{"format":"openforage-forager-releases/1","version":"1.1.0","commit":"abc","published_at":"2026-12-10T00:00:00Z","artifacts":{}}"#;
        let mut msg = Vec::from(MANIFEST_DOMAIN);
        msg.extend_from_slice(payload);
        let sig = signer_primary.sign(&msg);
        let sig_b64 = URL_SAFE_NO_PAD.encode(sig.to_bytes());

        assert!(verify_signed_manifest(payload, &sig_b64, &primary_vk).is_ok());
        assert!(verify_signed_manifest(payload, &sig_b64, &other_vk).is_err());
        assert!(verify_signed_manifest(b"", &sig_b64, &primary_vk).is_err());
        assert!(verify_signed_manifest(b"null", &sig_b64, &primary_vk).is_err());
        assert!(verify_signed_manifest(b"\xff\xfe", &sig_b64, &primary_vk).is_err());
        assert!(verify_signed_manifest(payload, "", &primary_vk).is_err());
        assert!(verify_signed_manifest(payload, "not-valid-base64!!!", &primary_vk).is_err());
        assert!(decode_verifying_key("short-key").is_err());
        assert!(decode_verifying_key("").is_err());
    }
}
