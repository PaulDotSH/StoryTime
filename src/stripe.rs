//! The two pieces of Stripe the backend needs: creating Checkout Sessions and checking webhook
//! signatures. A full SDK would be a large dependency for one API call.

use std::sync::OnceLock;
use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use sha2::Sha256;

use crate::config::StripeConfig;
use crate::error::{AppError, AppResult};

/// How old (or how far in the future) a webhook timestamp may be. Stripe's own libraries
/// use the same five minutes; it bounds how long a captured delivery can be replayed.
pub const TOLERANCE_SECS: i64 = 300;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum SignatureError {
    #[error("malformed Stripe-Signature header")]
    Malformed,
    #[error("timestamp outside the tolerance")]
    Expired,
    #[error("no matching v1 signature")]
    Mismatch,
}

/// Checks a `Stripe-Signature` header (`t=<unix>,v1=<hex>[,v1=...]`) against the raw request
/// body: HMAC-SHA256 over `"{t}.{body}"` keyed with the endpoint's signing secret.
/// `Mac::verify_slice` compares in constant time.
pub fn verify_signature(
    payload: &[u8],
    header: &str,
    secret: &str,
    now: i64,
) -> Result<(), SignatureError> {
    let mut timestamp = None;
    let mut signatures = Vec::new();
    for item in header.split(',') {
        match item.trim().split_once('=') {
            Some(("t", v)) => {
                timestamp = Some(v.parse::<i64>().map_err(|_| SignatureError::Malformed)?)
            }
            Some(("v1", v)) => signatures.push(v),
            _ => {}
        }
    }
    let timestamp = timestamp.ok_or(SignatureError::Malformed)?;
    if signatures.is_empty() {
        return Err(SignatureError::Malformed);
    }
    if (now - timestamp).abs() > TOLERANCE_SECS {
        return Err(SignatureError::Expired);
    }

    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes any key");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(payload);
    let matched = signatures
        .iter()
        .filter_map(|hex| decode_hex(hex))
        .any(|sig| mac.clone().verify_slice(&sig).is_ok());
    if matched {
        Ok(())
    } else {
        Err(SignatureError::Mismatch)
    }
}

/// The header value Stripe would send for `payload` at `timestamp`. Used by tests.
pub fn sign(payload: &[u8], secret: &str, timestamp: i64) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes any key");
    mac.update(format!("{timestamp}.").as_bytes());
    mac.update(payload);
    let hex: String = mac
        .finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("t={timestamp},v1={hex}")
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        // reqwest is built without a bundled crypto provider; use ring, as lettre already does.
        let _ = rustls::crypto::ring::default_provider().install_default();
        reqwest::Client::builder()
            .timeout(Duration::from_secs(8))
            .build()
            .expect("reqwest client")
    })
}

#[derive(Deserialize)]
pub struct CheckoutSession {
    pub id: String,
    pub url: String,
}

/// `POST /v1/checkout/sessions` with form-encoded `params`.
pub async fn create_checkout_session(
    config: &StripeConfig,
    params: &[(&str, String)],
) -> AppResult<CheckoutSession> {
    let res = http()
        .post(format!("{}/v1/checkout/sessions", config.api_base))
        .bearer_auth(&config.secret_key)
        .form(params)
        .send()
        .await
        .map_err(|e| AppError::internal(format!("stripe: {e}")))?;
    let status = res.status();
    if !status.is_success() {
        let body = res.text().await.unwrap_or_default();
        return Err(AppError::internal(format!("stripe {status}: {body}")));
    }
    res.json()
        .await
        .map_err(|e| AppError::internal(format!("stripe: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "whsec_unit";

    #[test]
    fn accepts_own_signature_and_rejects_tampering() {
        let body = br#"{"id":"evt_1"}"#;
        let header = sign(body, SECRET, 1_000_000);
        assert_eq!(verify_signature(body, &header, SECRET, 1_000_100), Ok(()));
        assert_eq!(
            verify_signature(br#"{"id":"evt_2"}"#, &header, SECRET, 1_000_100),
            Err(SignatureError::Mismatch)
        );
        assert_eq!(
            verify_signature(body, &header, "whsec_other", 1_000_100),
            Err(SignatureError::Mismatch)
        );
        assert_eq!(
            verify_signature(body, &header, SECRET, 1_000_301),
            Err(SignatureError::Expired)
        );
        assert_eq!(
            verify_signature(body, "v1=abcd", SECRET, 1_000_000),
            Err(SignatureError::Malformed)
        );
        // Extra schemes and rolled secrets: any one matching v1 is enough.
        let rolled = header.replacen("v1=", "v0=zz,v1=00ff,v1=", 1);
        assert_eq!(verify_signature(body, &rolled, SECRET, 1_000_000), Ok(()));
    }
}
