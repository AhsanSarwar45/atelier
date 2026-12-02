//! Checking that the owner, and not an agent, approved a grant.
//!
//! An approval is a WebAuthn assertion: the owner's passkey signs the grant's
//! challenge, and the root helper checks the signature against a public key it was
//! given when the passkey was added. An agent runs as the same user as the
//! app, so it can reach the root helper and read the app's data, but it cannot make
//! this signature.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use p256::ecdsa::{signature::Verifier as _, Signature, VerifyingKey};
use p256::pkcs8::DecodePublicKey as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// A passkey the root helper trusts: its credential id and public key, both
/// base64url. The key is an uncompressed P-256 point.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Trusted {
    pub credential_id: String,
    pub public_key: String,
}

/// An assertion as a browser returns it, every field base64url.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Assertion {
    pub credential_id: String,
    pub authenticator_data: String,
    #[serde(rename = "clientDataJSON")]
    pub client_data_json: String,
    pub signature: String,
}

fn decode(field: &str, value: &str) -> Result<Vec<u8>, String> {
    URL_SAFE_NO_PAD
        .decode(value.trim_end_matches('='))
        .map_err(|_| format!("{field} is not base64url"))
}

/// The key a browser gave when the passkey was made, as the uncompressed
/// point the root helper keeps. A browser's `getPublicKey()` gives SPKI; a point
/// already in that form is kept as it is.
pub fn normalise_key(public_key: &str) -> Result<String, String> {
    let bytes = decode("publicKey", public_key)?;
    let key = VerifyingKey::from_sec1_bytes(&bytes)
        .or_else(|_| VerifyingKey::from_public_key_der(&bytes))
        .map_err(|_| "publicKey is not a P-256 key".to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(key.to_encoded_point(false).as_bytes()))
}

/// Whether `origin` is served under `rp_id`: the same host or one beneath it.
fn origin_under(origin: &str, rp_id: &str) -> bool {
    let host = origin.split("://").nth(1).unwrap_or("").split(['/', ':']).next().unwrap_or("");
    host == rp_id || host.ends_with(&format!(".{rp_id}"))
}

/// Check `assertion` signs `challenge` with one of `trusted`, made for one of
/// `rp_ids` with the person present and verified.
pub fn verify(assertion: &Assertion, challenge: &str, trusted: &[Trusted], rp_ids: &[String]) -> Result<(), String> {
    let key = trusted
        .iter()
        .find(|t| t.credential_id == assertion.credential_id)
        .ok_or("this passkey is not trusted here")?;
    let client_bytes = decode("clientDataJSON", &assertion.client_data_json)?;
    let client: Value = serde_json::from_slice(&client_bytes).map_err(|_| "clientDataJSON is not JSON")?;
    if client["type"] != "webauthn.get" {
        return Err("the passkey did not sign an approval".into());
    }
    if client["challenge"].as_str() != Some(challenge) {
        return Err("the passkey signed a different request".into());
    }
    let authenticator = decode("authenticatorData", &assertion.authenticator_data)?;
    if authenticator.len() < 37 {
        return Err("authenticatorData is too short".into());
    }
    let rp = rp_ids
        .iter()
        .find(|rp| Sha256::digest(rp.as_bytes()).as_slice() == &authenticator[..32])
        .ok_or("the passkey was used for another site")?;
    if !origin_under(client["origin"].as_str().unwrap_or(""), rp) {
        return Err("the passkey was used from another site".into());
    }
    let flags = authenticator[32];
    if flags & 0x01 == 0 || flags & 0x04 == 0 {
        return Err("the passkey did not check it was you".into());
    }
    let public = VerifyingKey::from_sec1_bytes(&decode("publicKey", &key.public_key)?)
        .map_err(|_| "a trusted key is not a P-256 key")?;
    let signature = Signature::from_der(&decode("signature", &assertion.signature)?)
        .map_err(|_| "signature is not an ECDSA signature")?;
    let mut signed = authenticator;
    signed.extend(Sha256::digest(&client_bytes));
    public.verify(&signed, &signature).map_err(|_| "the signature does not match".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_origin_is_under_its_own_host_and_its_subdomains_only() {
        assert!(origin_under("https://atelier.test", "atelier.test"));
        assert!(origin_under("http://localhost:3008", "localhost"));
        assert!(origin_under("https://box.tail1.ts.net/x", "tail1.ts.net"));
        assert!(!origin_under("https://evilatelier.test", "atelier.test"));
        assert!(!origin_under("https://atelier.test.evil", "atelier.test"));
    }
}
