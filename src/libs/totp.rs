//! Two-step verification code (TOTP, RFC 6238).
//!
//! Accepts the key in base32, as sites show it in writing, or the whole
//! `otpauth://` address, which is what is inside the QR code.

use anyhow::{anyhow, Result};
use hmac::{Hmac, Mac};
use reqwest::Url;
use sha1::Sha1;
use sha2::{Sha256, Sha512};
use zeroize::Zeroizing;

enum Algorithm {
    Sha1,
    Sha256,
    Sha512,
}

pub struct Totp {
    secret: Zeroizing<Vec<u8>>,
    digits: u32,
    period: u64,
    algorithm: Algorithm,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Code {
    pub text: String,
    /// Seconds until this code expires.
    pub remaining: u64,
    pub period: u64,
}

impl Totp {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if !text.to_ascii_lowercase().starts_with("otpauth:") {
            return Ok(Self {
                secret: base32(text)?,
                digits: 6,
                period: 30,
                algorithm: Algorithm::Sha1,
            });
        }

        // The messages do not repeat the text: it contains the key.
        let url = Url::parse(text).map_err(|_| anyhow!("Invalid 2FA address"))?;
        if url.host_str() != Some("totp") {
            return Err(anyhow!("Only time-based 2FA codes are accepted"));
        }
        let get = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| Zeroizing::new(value.into_owned()))
        };
        let number = |name: &str, default: u64| match get(name) {
            Some(value) => value
                .parse::<u64>()
                .map_err(|_| anyhow!("Invalid 2FA address")),
            None => Ok(default),
        };
        let algorithm = get("algorithm").map(|name| name.to_ascii_uppercase());
        let totp = Self {
            secret: base32(&get("secret").ok_or_else(|| anyhow!("2FA address has no key"))?)?,
            digits: u32::try_from(number("digits", 6)?)?,
            period: number("period", 30)?,
            algorithm: match algorithm.as_deref() {
                None | Some("SHA1") => Algorithm::Sha1,
                Some("SHA256") => Algorithm::Sha256,
                Some("SHA512") => Algorithm::Sha512,
                Some(_) => return Err(anyhow!("Unsupported 2FA code type")),
            },
        };
        if !(6..=8).contains(&totp.digits) || !(1..=300).contains(&totp.period) {
            return Err(anyhow!("Unsupported 2FA code type"));
        }
        Ok(totp)
    }

    /// The code valid at the instant `now`, in seconds since 1970.
    pub fn at(&self, now: u64) -> Result<Code> {
        let step = (now / self.period).to_be_bytes();
        let hash = match self.algorithm {
            Algorithm::Sha1 => sign::<Hmac<Sha1>>(&self.secret, &step)?,
            Algorithm::Sha256 => sign::<Hmac<Sha256>>(&self.secret, &step)?,
            Algorithm::Sha512 => sign::<Hmac<Sha512>>(&self.secret, &step)?,
        };
        let offset = usize::from(hash[hash.len() - 1] & 0x0f);
        let mut word = [0u8; 4];
        word.copy_from_slice(&hash[offset..offset + 4]);
        let value = (u32::from_be_bytes(word) & 0x7fff_ffff) % 10u32.pow(self.digits);
        Ok(Code {
            text: format!("{value:0width$}", width = self.digits as usize),
            remaining: self.period - now % self.period,
            period: self.period,
        })
    }
}

fn sign<M: Mac + hmac::digest::KeyInit>(secret: &[u8], message: &[u8]) -> Result<Vec<u8>> {
    let mut mac = <M as hmac::digest::KeyInit>::new_from_slice(secret)
        .map_err(|_| anyhow!("Invalid 2FA key"))?;
    mac.update(message);
    Ok(mac.finalize().into_bytes().to_vec())
}

/// Base32 without requiring padding; spaces and hyphens are decoration from sites.
fn base32(text: &str) -> Result<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(Vec::with_capacity(text.len() * 5 / 8));
    let (mut buffer, mut bits) = (0u32, 0u32);
    for byte in text.bytes() {
        let value = match byte.to_ascii_uppercase() {
            letter @ b'A'..=b'Z' => letter - b'A',
            digit @ b'2'..=b'7' => digit - b'2' + 26,
            b' ' | b'-' | b'=' => continue,
            _ => {
                return Err(anyhow!(
                    "The 2FA key only has letters and the digits 2 to 7"
                ))
            }
        };
        buffer = (buffer << 5 | u32::from(value)) & 0xfff;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    if out.is_empty() {
        return Err(anyhow!("The 2FA key is empty or incomplete"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

    fn uri(key: &str, algorithm: &str) -> Totp {
        let uri = format!("otpauth://totp/Site:maria?secret={key}&digits=8&algorithm={algorithm}");
        Totp::parse(&uri).expect("uri")
    }

    /// Appendix B of RFC 6238.
    #[test]
    fn the_rfc_vectors_match() {
        let sha1 = uri(KEY, "SHA1");
        for (time, code) in [
            (59, "94287082"),
            (1_111_111_109, "07081804"),
            (1_234_567_890, "89005924"),
            (20_000_000_000, "65353130"),
        ] {
            assert_eq!(sha1.at(time).expect("code").text, code);
        }
        let sha256 = uri(
            "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZA",
            "SHA256",
        );
        assert_eq!(sha256.at(59).expect("code").text, "46119246");
        let long = "GEZDGNBVGY3TQOJQ".repeat(6) + "GEZDGNA";
        assert_eq!(uri(&long, "SHA512").at(59).expect("code").text, "90693936");
    }

    #[test]
    fn a_handwritten_key_uses_the_defaults() {
        let totp = Totp::parse(" gezd gnbv-gy3t qojq gezd gnbv gy3t qojq ").expect("key");
        let code = totp.at(59).expect("code");
        assert_eq!(code.text, "287082");
        assert_eq!((code.remaining, code.period), (1, 30));
        assert_eq!(totp.at(60).expect("code").remaining, 30);
    }

    #[test]
    fn unusable_keys_are_refused_without_echoing_them() {
        for bad in [
            "",
            "A",
            "senha-secreta-0189",
            "otpauth://hotp/x?secret=GEZDGNBV",
            "otpauth://totp/x",
            "otpauth://totp/x?secret=GEZDGNBV&digits=99",
            "otpauth://totp/x?secret=GEZDGNBV&period=0",
            "otpauth://totp/x?secret=GEZDGNBV&algorithm=MD5",
        ] {
            let error = Totp::parse(bad).err().expect(bad).to_string();
            assert!(!error.contains("secreta") && !error.contains("GEZD"));
        }
    }
}
