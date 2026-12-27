//! Release signing. Releases carry `seekr.exe.sig`: an Ed25519 signature (hex text) of the exact bytes of
//! `seekr.exe`. The matching public key is built into the app, so the updater refuses any file that was
//! not signed with the project's private key (kept only as the GitHub secret `SEEKR_SIGNING_KEY`).
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};

/// The public half of the release signing key (hex).
pub const PUBLIC_KEY_HEX: &str = "ee6c5abe35ae34fe95089dff5bb525a631185831ce40ca44656608c21131e645";

fn unhex<const N: usize>(s: &str, what: &str) -> Result<[u8; N], String> {
    let s = s.trim();
    if s.len() != N * 2 || !s.is_ascii() { return Err(format!("{what} must be {} hex characters", N * 2)); }
    let mut out = [0u8; N];
    for i in 0..N {
        out[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).map_err(|_| format!("{what} is not hex"))?;
    }
    Ok(out)
}

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

/// Public key (hex) for a private key given as 64 hex characters.
pub fn public_key_of(private_hex: &str) -> Result<String, String> {
    let k = SigningKey::from_bytes(&unhex::<32>(private_hex, "The signing key")?);
    Ok(hex(k.verifying_key().as_bytes()))
}

/// Signature (hex) of `data`.
pub fn sign(private_hex: &str, data: &[u8]) -> Result<String, String> {
    let k = SigningKey::from_bytes(&unhex::<32>(private_hex, "The signing key")?);
    Ok(hex(&k.sign(data).to_bytes()))
}

/// Check `data` against a signature with a given public key.
pub fn verify_with(public_hex: &str, data: &[u8], sig_text: &str) -> Result<(), String> {
    let pk = VerifyingKey::from_bytes(&unhex::<32>(public_hex, "The public key")?).map_err(|_| "The public key is not valid".to_string())?;
    let sig = Signature::from_bytes(&unhex::<64>(sig_text, "The signature")?);
    pk.verify(data, &sig).map_err(|_| "The signature does not match this file.".to_string())
}

/// Check `data` against the key built into the app.
pub fn verify(data: &[u8], sig_text: &str) -> Result<(), String> { verify_with(PUBLIC_KEY_HEX, data, sig_text) }
