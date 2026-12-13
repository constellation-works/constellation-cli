//! Checks a release checksum list's signature against the keys compiled in; imports error.
//!
//! A checksum that arrives beside the file it describes shows the download
//! was not damaged; it does not show who made it. A release is trusted only
//! when its checksum list carries a signature by a release key compiled into
//! this program. The scheme is the one Orbit's releases use: a detached RSA
//! PKCS#1 v1.5 signature over the SHA-256 of `<tool>-checksums.txt`,
//! published as `<tool>-checksums.txt.sig`, and the list holds one
//! `<hex>  <asset>` line per release asset.
//!
//! Pure: no network, no file and no clock. The caller passes the bytes and
//! the date, so expiry and revocation are testable.

use rsa::PublicKey;
use rsa::pkcs1v15::{Signature, VerifyingKey};
use rsa::pkcs8::DecodePublicKey as _;
use rsa::sha2::Sha256;
use rsa::signature::Verifier as _;
use time::Date;

use crate::error::Error;

/// Orbit's current release signing key, as Orbit's own installers hold it
/// (`orbit-release-key-3`).
const ORBIT_RELEASE_KEY_3: &str = "-----BEGIN PUBLIC KEY-----
MIIBojANBgkqhkiG9w0BAQEFAAOCAY8AMIIBigKCAYEAoQGLKOvvsvXriGIQ0oxA
PcDyVHLM1iqXBCYXg+blQU41haEkG1eYabvDfeGcyGaC4awW7Q2uCZK05+/Hdjpe
cRUVxP+QWKCAHyretQwOsoXzutZjJgId/ZRiUJPS/FeJOSv0xrayaol0tmfeJ4mH
gFseCLq+mIIWIPRvXmYiKaUB//bjF79w/m4VXlyBhfi6n+f6x2UPG+gjjsjwG6mn
Orec31AAFCIIX69YAd21D3MBc4S89/LoYZCq3neDscZ09Y+e6Jg2HpoBstvqSnq/
3s34unLuIRlyB8jyK8CrdzT1E6YVB7+riAjycE9XMlLOQ2xA4tl6CKIx5YTKHyeW
npMLlbzNaVfFT7p3IPTxsoEI0SB3ZtO7/XhzuOvOpklYcqjW2DGw/yzr2epAqHE/
y4rLO3hkxWhxfgF5KPSR2iftc3LMONRGWELK6jpD5KB7No5vwIvjpVPUc5xA45Xw
tT/bo0mm4TvrumxYr1xyEHrdum+ej/WYz/0BZQlwDOtXAgMBAAE=
-----END PUBLIC KEY-----";

/// Orbit's release keys.
const ORBIT: &[ReleaseKey] = &[ReleaseKey {
    id: "orbit-release-key-3",
    not_after: "2029-12-31",
    revoked_at: None,
    public_key_pem: ORBIT_RELEASE_KEY_3,
}];

/// Orbit's release keys and the test key, for this workspace's tests only.
#[cfg(feature = "test-release-key")]
const ORBIT_AND_TEST: &[ReleaseKey] = &[
    ORBIT[0],
    ReleaseKey {
        id: "test-release-key",
        not_after: "2099-12-31",
        revoked_at: None,
        public_key_pem: include_str!("../../testdata/test-release-key.pub.pem"),
    },
];

/// One release signing key this program trusts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReleaseKey {
    /// A stable label, such as `orbit-release-key-3`.
    pub id: &'static str,
    /// The last day it may verify a release, `YYYY-MM-DD`, inclusive.
    pub not_after: &'static str,
    /// Set once the key is withdrawn: a signature by it then fails.
    pub revoked_at: Option<&'static str>,
    /// The PKCS#8 public key, PEM.
    pub public_key_pem: &'static str,
}

/// The keys one tool's releases are signed with.
#[derive(Clone, Copy, Debug)]
pub struct ReleaseKeys {
    keys: &'static [ReleaseKey],
}

impl ReleaseKeys {
    /// Orbit's release keys.
    #[must_use]
    pub fn orbit() -> Self {
        #[cfg(feature = "test-release-key")]
        return Self {
            keys: ORBIT_AND_TEST,
        };
        #[cfg(not(feature = "test-release-key"))]
        Self { keys: ORBIT }
    }

    /// These keys: for a test that pins its own.
    #[must_use]
    pub fn of(keys: &'static [ReleaseKey]) -> Self {
        Self { keys }
    }

    /// The id of the key whose signature `signature` over `list` verifies.
    /// `list_name` names the list in a refusal; `today` decides expiry.
    /// Expiry and revocation are checked after a key verifies, so a list
    /// signed by a withdrawn key is reported as that.
    ///
    /// # Errors
    ///
    /// `signature_invalid` when no key verifies the signature;
    /// `signature_key_untrusted` when the key that does is revoked or
    /// expired.
    pub fn verify(
        &self,
        list_name: &str,
        list: &[u8],
        signature: &[u8],
        today: Date,
    ) -> Result<&'static str, cw_base::Error> {
        let today = format!(
            "{:04}-{:02}-{:02}",
            today.year(),
            u8::from(today.month()),
            today.day()
        );
        for key in self.keys {
            if !verifies(key, list, signature) {
                continue;
            }
            if let Some(revoked) = key.revoked_at {
                return Err(untrusted(list_name, key, format!("revoked {revoked}")));
            }
            // `YYYY-MM-DD` orders as text the way it orders as a date.
            if today.as_str() > key.not_after {
                return Err(untrusted(
                    list_name,
                    key,
                    format!("expired {}", key.not_after),
                ));
            }
            return Ok(key.id);
        }
        Err(Error::Signature {
            list: list_name.to_owned(),
            detail: String::from("no trusted release key made it"),
        }
        .into())
    }
}

/// The SHA-256 that `list` publishes for `asset`, as 64 lowercase hex
/// characters, or `None` when it names no such asset or its value is not a
/// digest. An entry may be path-qualified (`./dist/<asset>`); it matches on
/// the file name.
#[must_use]
pub fn checksum_for(list: &str, asset: &str) -> Option<String> {
    list.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let (hex, name) = (fields.next()?, fields.next()?);
        let name = name.trim_start_matches('*');
        let matches = name == asset || name.rsplit('/').next() == Some(asset);
        let valid = hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit());
        (matches && valid).then(|| hex.to_ascii_lowercase())
    })
}

/// Whether `key` verifies `signature` over `list`. A key that cannot be
/// read verifies nothing.
fn verifies(key: &ReleaseKey, list: &[u8], signature: &[u8]) -> bool {
    let Ok(public_key) = PublicKey::from_public_key_pem(key.public_key_pem) else {
        tracing::warn!(key = key.id, "a compiled-in release key cannot be read");
        return false;
    };
    let Ok(signature) = Signature::try_from(signature) else {
        return false;
    };
    VerifyingKey::<Sha256>::new(public_key)
        .verify(list, &signature)
        .is_ok()
}

/// The refusal of a signature by a key no longer trusted.
fn untrusted(list_name: &str, key: &ReleaseKey, why: String) -> cw_base::Error {
    Error::KeyNotTrusted {
        list: list_name.to_owned(),
        key: key.id,
        why,
    }
    .into()
}

#[cfg(test)]
mod tests;
