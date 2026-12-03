use anyhow::{anyhow, bail, Result};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::Utc;
use hmac::{Hmac, Mac};
use qrcode::render::svg;
use qrcode::QrCode;
use rand::rngs::OsRng;
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration as StdDuration, Instant};
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;
type HmacSha1 = Hmac<Sha1>;

/// Shortened Relay JWT TTL: 24 hours (paired with `POST /api/v1/auth/refresh`).
pub const RELAY_JWT_TTL_SECS: i64 = 24 * 3600;
const RATE_LIMIT_FREE_ATTEMPTS: u32 = 5;
const RATE_LIMIT_MAX_BACKOFF_SECS: u64 = 900;

#[derive(Debug, Default)]
struct RateBucket {
    failures: u32,
    locked_until: Option<Instant>,
}

/// Per-IP + per-account exponential backoff lockout tracker for Relay auth & claim endpoints.
#[derive(Debug, Default)]
pub struct AuthRateLimiter {
    buckets: Mutex<HashMap<String, RateBucket>>,
}

impl AuthRateLimiter {
    pub fn check(&self, keys: &[&str]) -> std::result::Result<(), u64> {
        let now = Instant::now();
        let map = self.buckets.lock().unwrap();
        let mut max_wait = 0u64;
        for k in keys {
            if let Some(b) = map.get(*k) {
                if let Some(until) = b.locked_until {
                    if until > now {
                        let rem = until.duration_since(now).as_secs().max(1);
                        max_wait = max_wait.max(rem);
                    }
                }
            }
        }
        if max_wait > 0 {
            Err(max_wait)
        } else {
            Ok(())
        }
    }

    pub fn record_failure(&self, keys: &[&str]) -> u32 {
        let now = Instant::now();
        let mut map = self.buckets.lock().unwrap();
        let mut worst = 0u32;
        for k in keys {
            let entry = map.entry((*k).to_string()).or_default();
            entry.failures = entry.failures.saturating_add(1);
            if entry.failures >= RATE_LIMIT_FREE_ATTEMPTS {
                let exp = (entry.failures - RATE_LIMIT_FREE_ATTEMPTS).min(10);
                let delay_s = (5u64.saturating_mul(1u64 << exp)).min(RATE_LIMIT_MAX_BACKOFF_SECS);
                entry.locked_until = Some(now + StdDuration::from_secs(delay_s));
            }
            worst = worst.max(entry.failures);
        }
        worst
    }

    pub fn record_success(&self, keys: &[&str]) {
        let mut map = self.buckets.lock().unwrap();
        for k in keys {
            map.remove(*k);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JwtClaims {
    pub sub: String,
    pub email: String,
    pub jti: String,
    pub exp: i64,
    pub iat: i64,
}

pub fn hash_password(password: &str) -> Result<String> {
    if password.len() < 8 {
        bail!("Password must be at least 8 characters");
    }
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow!("Argon2 hash failed: {e}"))?
        .to_string();
    Ok(hash)
}

pub fn verify_password(password: &str, phc_hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(phc_hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

/// Issue an HS256-signed JWT with unique `jti` valid for `ttl_seconds`.
pub fn issue_jwt(user_id: &str, email: &str, secret: &[u8], ttl_seconds: i64) -> Result<String> {
    let now = Utc::now().timestamp();
    let header_b64 = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let claims = JwtClaims {
        sub: user_id.to_string(),
        email: email.to_string(),
        jti: Uuid::new_v4().to_string(),
        iat: now,
        exp: now + ttl_seconds,
    };
    let payload_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims)?);
    let signing_input = format!("{header_b64}.{payload_b64}");

    let mut mac = HmacSha256::new_from_slice(secret)?;
    mac.update(signing_input.as_bytes());
    let sig_b64 = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    Ok(format!("{signing_input}.{sig_b64}"))
}

/// Verify an HS256 JWT signature and expiration.
pub fn verify_jwt(token: &str, secret: &[u8]) -> Result<JwtClaims> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        bail!("Malformed JWT");
    }
    let signing_input = format!("{}.{}", parts[0], parts[1]);
    let sig = URL_SAFE_NO_PAD
        .decode(parts[2])
        .map_err(|_| anyhow!("Invalid JWT signature encoding"))?;
    let mut mac = HmacSha256::new_from_slice(secret)?;
    mac.update(signing_input.as_bytes());
    mac.verify_slice(&sig)
        .map_err(|_| anyhow!("Invalid JWT signature"))?;

    let payload_bytes = URL_SAFE_NO_PAD
        .decode(parts[1])
        .map_err(|_| anyhow!("Invalid JWT payload encoding"))?;
    let claims: JwtClaims = serde_json::from_slice(&payload_bytes)?;
    if Utc::now().timestamp() > claims.exp {
        bail!("JWT token expired");
    }
    Ok(claims)
}

/// Generate a Base32 RFC 4648 TOTP secret (20 random bytes -> 32 Base32 chars).
pub fn generate_totp_secret() -> String {
    let mut raw = [0u8; 20];
    OsRng.fill(&mut raw);
    base32_encode(&raw)
}

pub fn totp_otpauth_uri(email: &str, secret_b32: &str) -> String {
    format!("otpauth://totp/OpenSolarPi:{email}?secret={secret_b32}&issuer=OpenSolarPi&digits=6&period=30")
}

/// Render an otpauth URI as a self-contained SVG QR code for scanning with
/// Google Authenticator or any TOTP app (same rendering as the Pi pairing QR).
pub fn totp_qr_svg(uri: &str) -> Result<String> {
    let code = QrCode::new(uri.as_bytes()).map_err(|e| anyhow!("QR encode failed: {e}"))?;
    Ok(code
        .render::<svg::Color>()
        .min_dimensions(200, 200)
        .dark_color(svg::Color("#111315"))
        .light_color(svg::Color("#ffffff"))
        .quiet_zone(true)
        .build())
}

/// Compute 6-digit RFC 6238 TOTP code for a given 30-second step.
pub fn totp_code_for_step(secret_b32: &str, step: u64) -> Result<String> {
    let key = base32_decode(secret_b32)?;
    let mut mac = HmacSha1::new_from_slice(&key)?;
    mac.update(&step.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let offset = (hash[19] & 0x0f) as usize;
    let bin_code = (((hash[offset] & 0x7f) as u32) << 24)
        | ((hash[offset + 1] as u32) << 16)
        | ((hash[offset + 2] as u32) << 8)
        | (hash[offset + 3] as u32);
    Ok(format!("{:06}", bin_code % 1_000_000))
}

fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Verify a 6-digit TOTP code allowing ±1 time step (30s clock skew tolerance)
/// using constant-time byte comparison across all candidate windows, returning
/// the matched 30-second step for replay protection.
pub fn verify_totp_step(secret_b32: &str, code: &str) -> Option<u64> {
    let cleaned = code.trim();
    if cleaned.len() != 6 || !cleaned.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let now_step = (Utc::now().timestamp().max(0) as u64) / 30;
    let mut matched_step: Option<u64> = None;
    for delta in [-1i64, 0, 1] {
        let step = (now_step as i64 + delta).max(0) as u64;
        if let Ok(expected) = totp_code_for_step(secret_b32, step) {
            if constant_time_str_eq(&expected, cleaned) {
                matched_step = Some(step);
            }
        }
    }
    matched_step
}

/// Verify a 6-digit TOTP code allowing ±1 time step (30s clock skew tolerance)
/// using constant-time byte comparison across all candidate windows.
#[cfg(test)]
pub fn verify_totp(secret_b32: &str, code: &str) -> bool {
    verify_totp_step(secret_b32, code).is_some()
}

pub fn random_challenge_b64() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn base32_encode(data: &[u8]) -> String {
    const ALPH: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let mut bits = 0u32;
    let mut bit_count = 0u8;
    for &b in data {
        bits = (bits << 8) | (b as u32);
        bit_count += 8;
        while bit_count >= 5 {
            bit_count -= 5;
            out.push(ALPH[((bits >> bit_count) & 0x1F) as usize] as char);
        }
    }
    if bit_count > 0 {
        out.push(ALPH[((bits << (5 - bit_count)) & 0x1F) as usize] as char);
    }
    out
}

fn base32_decode(s: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut bits = 0u32;
    let mut bit_count = 0u8;
    for ch in s.trim().bytes() {
        if ch == b'=' || ch == b' ' || ch == b'-' {
            continue;
        }
        let val = match ch.to_ascii_uppercase() {
            b'A'..=b'Z' => ch.to_ascii_uppercase() - b'A',
            b'2'..=b'7' => ch - b'2' + 26,
            _ => bail!("Invalid base32 character"),
        };
        bits = (bits << 5) | (val as u32);
        bit_count += 5;
        if bit_count >= 8 {
            bit_count -= 8;
            out.push(((bits >> bit_count) & 0xFF) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argon2_jwt_and_totp_roundtrip() {
        let hash = hash_password("solar-secret-42").unwrap();
        assert!(verify_password("solar-secret-42", &hash));
        assert!(!verify_password("wrong-pass", &hash));

        let secret = b"super-secret-relay-key";
        let jwt = issue_jwt("u1", "owner@example.com", secret, 3600).unwrap();
        let claims = verify_jwt(&jwt, secret).unwrap();
        assert_eq!(claims.sub, "u1");
        assert_eq!(claims.email, "owner@example.com");
        assert!(verify_jwt(&jwt, b"wrong-secret").is_err());

        let totp_secret = generate_totp_secret();
        let step = (Utc::now().timestamp() as u64) / 30;
        let code = totp_code_for_step(&totp_secret, step).unwrap();
        assert_eq!(code.len(), 6);
        assert!(verify_totp(&totp_secret, &code));
        let mut wrong_bytes = code.as_bytes().to_vec();
        wrong_bytes[5] = if wrong_bytes[5] == b'0' { b'1' } else { b'0' };
        let wrong_code = String::from_utf8(wrong_bytes).unwrap();
        assert!(!verify_totp(&totp_secret, &wrong_code));
        assert!(!verify_totp(&totp_secret, "00000"));
        assert!(!verify_totp(&totp_secret, "abcdef"));
        assert!(constant_time_str_eq("123456", "123456"));
        assert!(!constant_time_str_eq("123456", "123457"));
        assert!(!constant_time_str_eq("123456", "12345"));

        // The otpauth URI renders as a real QR SVG for authenticator apps.
        let uri = totp_otpauth_uri("owner@example.com", &totp_secret);
        assert!(uri.starts_with("otpauth://totp/OpenSolarPi:owner@example.com?secret="));
        let qr = totp_qr_svg(&uri).unwrap();
        assert!(qr.contains("<svg"));
        assert!(qr.contains("</svg>"));
    }
}
