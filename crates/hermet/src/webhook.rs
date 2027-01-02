//! Webhook signature verification (plan 12.1, D33). It also runs outside Workers, so it is tested natively.
//!
//! For events another service reports by POST, the sender is verified by signature, not by Origin or session.
//! Verification is chosen from the forms Hermet provides (`Verify::stripe`, `Verify::hmac_sha256`). There is no way for a site
//! to write its own verification (because it could write "always accept").

/// Body size limit (bytes). The 64 KiB for forms and APIs is sometimes not enough for large events (such as invoice line items).
pub const WEBHOOK_BODY_LIMIT: usize = 1024 * 1024;
/// Refuse if the signature timestamp is further than this from now (seconds). Prevents replay of captured notifications.
pub const WEBHOOK_TOLERANCE_SECS: u64 = 300;

/// HMAC-SHA256 (RFC 2104). SHA-256 comes from hermet-syntax.
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    hermet_syntax::hmac_sha256(key, message)
}

fn hmac_sha256_parts(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&hermet_syntax::sha256(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0u8; BLOCK];
    let mut opad = [0u8; BLOCK];
    for i in 0..BLOCK {
        ipad[i] = k[i] ^ 0x36;
        opad[i] = k[i] ^ 0x5c;
    }
    let mut inner = hermet_syntax::Sha256::new();
    inner.update(&ipad);
    for part in parts {
        inner.update(part);
    }
    let inner_digest = inner.finalize();

    let mut outer = hermet_syntax::Sha256::new();
    outer.update(&opad);
    outer.update(&inner_digest);
    outer.finalize()
}

/// Constant-time comparison. It does not exit early on a difference, so the time taken does not leak how many bytes matched.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if b.len() % 2 != 0 {
        return None;
    }
    let v = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    b.chunks(2)
        .map(|p| Some(v(p[0])? << 4 | v(p[1])?))
        .collect()
}

fn from_base64(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_end_matches('=');
    let v = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    };
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        acc = acc << 6 | v(c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Why verification refused. Not shown in the response, only logged (gives the sender no clues).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyError {
    /// No signature header
    Missing,
    /// The header format cannot be parsed
    Malformed,
    /// The timestamp is too far from now
    Stale,
    /// The signature does not match
    Mismatch,
}

/// Stripe's form: `Stripe-Signature: t=timestamp,v1=signature[,v1=signature…]`. The signature is the hex of `HMAC-SHA256(secret, "timestamp.body")`.
/// With multiple `v1`, it is enough that any one matches any one of the given secrets (both old and new pass while a secret is rotated).
/// Refuses if the timestamp is further than `WEBHOOK_TOLERANCE_SECS` from now (past or future).
pub fn verify_stripe(
    header: Option<&str>,
    body: &[u8],
    secrets: &[&str],
    now_secs: u64,
) -> Result<(), VerifyError> {
    let header = header.ok_or(VerifyError::Missing)?;
    let mut timestamp: Option<&str> = None;
    let mut signatures: Vec<Vec<u8>> = Vec::new();
    for part in header.split(',') {
        let (k, v) = part.trim().split_once('=').ok_or(VerifyError::Malformed)?;
        match k {
            "t" => timestamp = Some(v),
            "v1" => signatures.push(from_hex(v).ok_or(VerifyError::Malformed)?),
            _ => {} // Unknown forms such as v0 are skipped
        }
    }
    let timestamp = timestamp
        .filter(|t| !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit()))
        .ok_or(VerifyError::Malformed)?;
    if signatures.is_empty() {
        return Err(VerifyError::Malformed);
    }
    let t: u64 = timestamp.parse().map_err(|_| VerifyError::Malformed)?;
    // Check the signature first and only then the timestamp (answering "too old" from the timestamp alone would let anyone probe the time window without a signature)
    let mut matched = false;
    for secret in secrets {
        let want = hmac_sha256_parts(secret.as_bytes(), &[timestamp.as_bytes(), b".", body]);
        for got in &signatures {
            matched |= constant_time_eq(&want, got);
        }
    }
    if !matched {
        return Err(VerifyError::Mismatch);
    }
    if now_secs.abs_diff(t) > WEBHOOK_TOLERANCE_SECS {
        return Err(VerifyError::Stale);
    }
    Ok(())
}

/// A common form: the header carries `HMAC-SHA256(secret, body)` of the body, in hex or Base64. It may start with `sha256=`.
/// It has no timestamp, so it cannot prevent replay (the handler tells a second delivery of the same event apart).
pub fn verify_hmac(header: Option<&str>, body: &[u8], secrets: &[&str]) -> Result<(), VerifyError> {
    let value = header.ok_or(VerifyError::Missing)?.trim();
    let value = value.strip_prefix("sha256=").unwrap_or(value);
    // 64 characters if hex. Otherwise read as Base64
    let got = if value.len() == 64 {
        from_hex(value)
    } else {
        None
    }
    .or_else(|| from_base64(value))
    .filter(|g| g.len() == 32)
    .ok_or(VerifyError::Malformed)?;
    let mut matched = false;
    for secret in secrets {
        matched |= constant_time_eq(&hmac_sha256(secret.as_bytes(), body), &got);
    }
    if matched {
        Ok(())
    } else {
        Err(VerifyError::Mismatch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        hermet_syntax::hex(b)
    }

    #[test]
    fn hmac_rfc4231_vectors() {
        // Test values from RFC 4231 (1, 2, 6: a secret longer than the block)
        assert_eq!(
            hex(&hmac_sha256(&[0x0b; 20], b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex(&hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn constant_time() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert!(constant_time_eq(b"", b""));
    }

    fn stripe_header(secret: &str, t: u64, body: &[u8]) -> String {
        let mut signed = format!("{t}.").into_bytes();
        signed.extend_from_slice(body);
        format!("t={t},v1={}", hex(&hmac_sha256(secret.as_bytes(), &signed)))
    }

    #[test]
    fn stripe() {
        let (secret, now) = ("whsec_test", 1_800_000_000u64);
        let body = br#"{"id":"evt_1","type":"x"}"#;
        let good = stripe_header(secret, now, body);
        assert_eq!(verify_stripe(Some(&good), body, &[secret], now), Ok(()));
        // Within the window (up to exactly 5 minutes). Past and future
        assert_eq!(
            verify_stripe(
                Some(&stripe_header(secret, now - 300, body)),
                body,
                &[secret],
                now
            ),
            Ok(())
        );
        assert_eq!(
            verify_stripe(
                Some(&stripe_header(secret, now + 300, body)),
                body,
                &[secret],
                now
            ),
            Ok(())
        );
        assert_eq!(
            verify_stripe(
                Some(&stripe_header(secret, now - 301, body)),
                body,
                &[secret],
                now
            ),
            Err(VerifyError::Stale)
        );
        assert_eq!(
            verify_stripe(
                Some(&stripe_header(secret, now + 301, body)),
                body,
                &[secret],
                now
            ),
            Err(VerifyError::Stale)
        );
        // Body differs by 1 byte, wrong secret, signature differs by 1 character
        assert_eq!(
            verify_stripe(Some(&good), br#"{"id":"evt_2","type":"x"}"#, &[secret], now),
            Err(VerifyError::Mismatch)
        );
        assert_eq!(
            verify_stripe(Some(&good), body, &["other"], now),
            Err(VerifyError::Mismatch)
        );
        let mut bad = good.clone();
        let last = if bad.ends_with('0') { '1' } else { '0' };
        bad.pop();
        bad.push(last);
        assert_eq!(
            verify_stripe(Some(&bad), body, &[secret], now),
            Err(VerifyError::Mismatch)
        );
        // Rewriting only the timestamp does not pass (the timestamp is part of the signature)
        let moved = good.replace(&format!("t={now}"), &format!("t={}", now + 1));
        assert_eq!(
            verify_stripe(Some(&moved), body, &[secret], now),
            Err(VerifyError::Mismatch)
        );
        // Even with an old timestamp, a signature mismatch is "mismatch" (no probing the time window without a signature)
        assert_eq!(
            verify_stripe(
                Some(&format!("t={},v1={}", now - 9999, "00".repeat(32))),
                body,
                &[secret],
                now
            ),
            Err(VerifyError::Mismatch)
        );
        // Secret rotation: a signature with either old or new passes. With two v1 values, it passes if either matches
        assert_eq!(
            verify_stripe(
                Some(&stripe_header("old", now, body)),
                body,
                &["new", "old"],
                now
            ),
            Ok(())
        );
        let two = format!(
            "{},v1={}",
            stripe_header("zzz", now, body),
            good.split("v1=").nth(1).unwrap()
        );
        assert_eq!(verify_stripe(Some(&two), body, &[secret], now), Ok(()));
        // Unknown forms (v0) are skipped
        assert_eq!(
            verify_stripe(Some(&format!("{good},v0=abc")), body, &[secret], now),
            Ok(())
        );
        // Missing, broken
        assert_eq!(
            verify_stripe(None, body, &[secret], now),
            Err(VerifyError::Missing)
        );
        for broken in [
            "",
            "t=1",
            "v1=00",
            "t=abc,v1=00",
            "t=1,v1=zz",
            "t=1,v1=0",
            "garbage",
            "t=,v1=00",
        ] {
            assert_eq!(
                verify_stripe(Some(broken), body, &[secret], now),
                Err(VerifyError::Malformed),
                "{broken:?}"
            );
        }
        // With no secrets at all, nothing passes
        assert_eq!(
            verify_stripe(Some(&good), body, &[], now),
            Err(VerifyError::Mismatch)
        );
    }

    #[test]
    fn plain_hmac() {
        let (secret, body) = ("s3cret", b"payload".as_slice());
        let mac = hmac_sha256(secret.as_bytes(), body);
        let h = hex(&mac);
        let b64 = hermet_syntax::base64(&mac);
        for ok in [
            h.clone(),
            h.to_uppercase(),
            format!("sha256={h}"),
            b64.clone(),
            format!(" {b64} "),
        ] {
            assert_eq!(verify_hmac(Some(&ok), body, &[secret]), Ok(()), "{ok}");
        }
        assert_eq!(
            verify_hmac(Some(&h), b"payload2", &[secret]),
            Err(VerifyError::Mismatch)
        );
        assert_eq!(
            verify_hmac(Some(&h), body, &["x"]),
            Err(VerifyError::Mismatch)
        );
        assert_eq!(verify_hmac(Some(&h), body, &["x", secret]), Ok(()));
        assert_eq!(
            verify_hmac(None, body, &[secret]),
            Err(VerifyError::Missing)
        );
        for broken in ["", "abc", "sha256=zz", &h[..62], "!!!!"] {
            assert_eq!(
                verify_hmac(Some(broken), body, &[secret]),
                Err(VerifyError::Malformed),
                "{broken:?}"
            );
        }
    }
}
