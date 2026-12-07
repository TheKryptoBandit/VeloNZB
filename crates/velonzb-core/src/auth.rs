use chrono::Utc;
use hmac::{Hmac, Mac};
use rand::Rng;
use sha2::Sha256;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

const DEFAULT_ITERATIONS: u32 = 100_000;

/// Hashes a plaintext password using RFC 2898 PBKDF2-HMAC-SHA256 with a random 16-byte salt.
/// Encoded format: `pbkdf2_sha256$<iterations>$<salt_hex>$<hash_hex>`.
pub fn hash_password(password: &str) -> String {
    let mut salt = [0u8; 16];
    rand::thread_rng().fill(&mut salt);
    let dk = pbkdf2_hmac_sha256(password.as_bytes(), &salt, DEFAULT_ITERATIONS);
    format!(
        "pbkdf2_sha256${DEFAULT_ITERATIONS}${}${}",
        hex::encode(salt),
        hex::encode(dk)
    )
}

/// Verifies a plaintext password against a stored PBKDF2-HMAC-SHA256 hash in constant time.
pub fn verify_password(password: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 4 || parts[0] != "pbkdf2_sha256" {
        return false;
    }
    let Ok(iters) = parts[1].parse::<u32>() else {
        return false;
    };
    if !(1_000..=2_000_000).contains(&iters) {
        return false;
    }
    let (Ok(salt), Ok(expected)) = (hex::decode(parts[2]), hex::decode(parts[3])) else {
        return false;
    };
    if expected.len() != 32 {
        return false;
    }
    let actual = pbkdf2_hmac_sha256(password.as_bytes(), &salt, iters);
    bool::from(actual.as_slice().ct_eq(expected.as_slice()))
}

/// Generates a 32-byte random hex secret for HMAC session token signing.
pub fn generate_session_secret() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill(&mut bytes);
    hex::encode(bytes)
}

/// Issues an HMAC-SHA256 signed stateless session token `<hex(username:exp)>.<hex(sig)>`.
pub fn issue_session_token(username: &str, secret: &str, ttl_secs: i64) -> String {
    let exp = Utc::now().timestamp().saturating_add(ttl_secs.max(60));
    let payload = format!("{username}\n{exp}");
    let payload_hex = hex::encode(payload.as_bytes());
    let sig = sign_hex(&payload_hex, secret);
    format!("{payload_hex}.{sig}")
}

/// Validates a signed session token and returns the authenticated username if valid and unexpired.
pub fn verify_session_token(token: &str, secret: &str) -> Option<String> {
    if secret.is_empty() {
        return None;
    }
    let (payload_hex, sig_hex) = token.split_once('.')?;
    let expected_sig = sign_hex(payload_hex, secret);
    if sig_hex.len() != expected_sig.len()
        || !bool::from(sig_hex.as_bytes().ct_eq(expected_sig.as_bytes()))
    {
        return None;
    }
    let raw = hex::decode(payload_hex).ok()?;
    let text = String::from_utf8(raw).ok()?;
    let (username, exp_str) = text.split_once('\n')?;
    let exp: i64 = exp_str.parse().ok()?;
    if Utc::now().timestamp() > exp || username.is_empty() {
        return None;
    }
    Some(username.to_string())
}

/// Constant-time string comparison helper (returns false when `expected` is empty).
pub fn constant_time_eq(provided: &str, expected: &str) -> bool {
    !expected.is_empty()
        && provided.len() == expected.len()
        && bool::from(provided.as_bytes().ct_eq(expected.as_bytes()))
}

fn sign_hex(data: &str, secret: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key size");
    mac.update(data.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// Single-block (32-byte) RFC 2898 PBKDF2-HMAC-SHA256.
fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut mac = HmacSha256::new_from_slice(password).expect("HMAC accepts any key size");
    mac.update(salt);
    mac.update(&1u32.to_be_bytes());
    let mut u: [u8; 32] = mac.finalize().into_bytes().into();
    let mut out = u;

    for _ in 1..iterations {
        let mut m = HmacSha256::new_from_slice(password).expect("HMAC accepts any key size");
        m.update(&u);
        u = m.finalize().into_bytes().into();
        for (o, b) in out.iter_mut().zip(u.iter()) {
            *o ^= *b;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pbkdf2_password_roundtrip_and_rejection() {
        let h = hash_password("correct-horse-battery");
        assert!(h.starts_with("pbkdf2_sha256$"));
        assert!(verify_password("correct-horse-battery", &h));
        assert!(!verify_password("wrong-password", &h));
        assert!(!verify_password("", &h));
    }

    #[test]
    fn session_token_sign_verify_and_tamper_reject() {
        let secret = generate_session_secret();
        let tok = issue_session_token("admin", &secret, 3600);
        assert_eq!(verify_session_token(&tok, &secret).as_deref(), Some("admin"));
        assert!(verify_session_token(&tok, "wrong-secret").is_none());
        let tampered = format!("{tok}00");
        assert!(verify_session_token(&tampered, &secret).is_none());
    }
}
