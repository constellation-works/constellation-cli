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

/// Canon's release signing key, committed in Canon's repository as
/// `release-signing.pub` (`canon-release-key-1`).
const CANON_RELEASE_KEY_1: &str = "-----BEGIN PUBLIC KEY-----
MIIBojANBgkqhkiG9w0BAQEFAAOCAY8AMIIBigKCAYEA7D3rxwwElVUqOdbcsW9f
bxML9KH9232QsG3ClLJMaiVhTKRAHixYjdNKaulk89W25Y02jVCgFEwOJ3Iiz8Zd
5pzPgrGp72J5cMdm+BrOMsQdh87VzVMPfHGlCYBVj5HXZ+1ugtOOcwBdtN69HPyM
DsrBG1/tHm1LYGR7lOW+ya6GMf3VujsaM+oO4fVraJoyE4PYPzT+uzKyh26QjkQz
Np0GQk5l3LcdvgSa21mYo44qZIax6TDxmtAII+tRmv3QHI/ZHKytL+l+8XYnK34l
eckVHQgsPbl2yKqDSpbG1FKiU6MLEmCqK/EBewzIPD98PHOisBBFl+0bXqnhxL0B
VXrLM68B0J/fJBjeY5vL4evGXImPXdSF7x1ZLZu+W21ICXHn8NBSlw34FORrWKkg
IFvgyyI8ROtA/ZH1tJvQ7q6MVe5Gzv/e8L7MuYqFWGUsfFR3SxvcUWAlAQts9DYk
sCQX5Qo3n01teP/ocKo8w3YK83jpLhX2M+uR691DC0FFAgMBAAE=
-----END PUBLIC KEY-----";

/// Canon's release keys.
const CANON: &[ReleaseKey] = &[ReleaseKey {
    id: "canon-release-key-1",
    not_after: "2029-12-31",
    revoked_at: None,
    public_key_pem: CANON_RELEASE_KEY_1,
}];

/// Scribe's release signing key, committed in Scribe's repository as
/// `release-signing.pub` (`scribe-release-key-2`).
const SCRIBE_RELEASE_KEY_2: &str = "-----BEGIN PUBLIC KEY-----
MIIBojANBgkqhkiG9w0BAQEFAAOCAY8AMIIBigKCAYEA524vl0Mb5eBHF0hYXb9U
QRJB9zG4sNX75hk2ruuw9fn6PUHSgeVUvAI1pShbBfgaC9oBk9DyTM8NkMOnMKHO
mYk4+8zvk8N66APtJxpFgtnWTcrBehOqKYP8l1aIAs/Bz9uV95qvlYs7QmK3F9xg
UrxOzK116z+Fk83OycOVVxzXDPNFMzQH6BEb4AkysQLj2nb8v+FVFg16hiA/XeWu
TJXauklDZMgGBM8JHryJ2UkfcxcBedYtVsVQ7fNiS65tOIPRAiQmb84BvWcsIY7c
kJ+A3P2ZJCu0GUxUnMUnZjuOFYp8ECZlIF7kQAYafrFe97vS5N+YmhiVWJUhpBiB
oAXZZ0QZU+2SsMQZmJyEF6a0QHUUIEFHHCjSfWgaeMGKVNkrmE6EjfV+yUEYGUBn
deAlohKiM/hVW77SY0F62nUb1FqCfCj+77ZIJpUHfu1gH3QRzHbhatBQ1ml7bLnz
UK0VccdrcAr9lmMbKrUGJSOxuslLV3YcCieGFTJTIqVbAgMBAAE=
-----END PUBLIC KEY-----
";

/// Scribe's release keys.
const SCRIBE: &[ReleaseKey] = &[ReleaseKey {
    id: "scribe-release-key-2",
    not_after: "2029-12-31",
    revoked_at: None,
    public_key_pem: SCRIBE_RELEASE_KEY_2,
}];

/// Formation's release signing key up to 0.5.0 (`formation-release-key-1`).
const FORMATION_RELEASE_KEY_1: &str = "-----BEGIN PUBLIC KEY-----
MIIBojANBgkqhkiG9w0BAQEFAAOCAY8AMIIBigKCAYEAsJLQ0v9H+bxoOkUweHnQ
Ytrc6BwxUKEi2VtURhRPkJE1NV4vB0lFU3E21O9gyzDLIDGh7K3xQxZBzYQuyHAY
ejIQJcUslyw36ijD9EgTGCH1BKh7ChI8EcPaZ+xdzzdeX5M+MmGviSBaX3Lb63jB
+IOP25aH4igo9oejPjPIUomKHjpImJhES9I2iABTs/TFqSJZYhLnoP5wUfQwqKRm
IeyzXX4ddTay8EKR6Op50o6GvkfwsCBy9k8zlZaQKZa5VYj+VvmP4bddwI2qkZ7f
WFv2DGzx0Mkh7HJhc6Oz5wP/KxbOhATbUcsHjhk4XXnWkiP5I0eLSF54I7IXrOWR
LnI8p14fppLsztdiZGewSorVHYXh5KdJiINWHHo/kUsQig7IbRv7Pd8EO6ERxeiD
PzJso+pj8W4mTRiK5U8K2NK9fOfXWDh7I6Q0Ek5C4KeZOhotDflj1pKNC2biZOMb
Z2L0TXKCEmh3LnSMCW52Vp0bF5G22dbdKaad90GMmwylAgMBAAE=
-----END PUBLIC KEY-----";

/// Formation's release signing key from 0.6.0, committed in Formation's
/// repository as `release-signing.pub` (`formation-release-key-2`).
const FORMATION_RELEASE_KEY_2: &str = "-----BEGIN PUBLIC KEY-----
MIIBojANBgkqhkiG9w0BAQEFAAOCAY8AMIIBigKCAYEAoVIRPEj4rzgBViTkdNhD
iUWbU+0sgVPb0vXyqZcSAO59ZU2HMgc0Hc4wPt2MZJbK48FUkV/nFWxp4DXTji8b
u0zLtCxWyu0Bpu67zRZkEJqpxot3H+lA9Q6KgKKG2Tp9qGSl5PgfxIXuf3zSKbMC
8UHbMrwH4FfjdFidoNsdNh/nReUuynk4twZGv6HY75Oyj2i407YIJrosdGYJ3/gr
LVTOYtUex5krgAnkb2msUagyPw2FWf4fHU+FH9LfOhwjaQBtHfP21gmWAy8xZjS1
mksa0Qbi1UuZCjDbhLkpYNdHWcj+oQmOXA2U5uYo7wPPDeE3fK0BD2posd2UlFiF
bI63vg/INyR4K9mS99dem3aYoE0WoclXTaXDoLcQlwYCZeWFjW67aJgJ3BsduBJX
xLDqhOWA8WJSRp8lq0numb51RgEGWguHHYgYy4vA/dOrkVj77Cdwfx+9EbVOJoCc
DVb8xb/uo3Tz6OsmXwvcX0N6/ydw2SCRztTxlQemoqj5AgMBAAE=
-----END PUBLIC KEY-----";

/// Formation's release keys: key 1 signed releases up to 0.5.0.
const FORMATION: &[ReleaseKey] = &[
    ReleaseKey {
        id: "formation-release-key-1",
        not_after: "2029-12-31",
        revoked_at: None,
        public_key_pem: FORMATION_RELEASE_KEY_1,
    },
    ReleaseKey {
        id: "formation-release-key-2",
        not_after: "2029-12-31",
        revoked_at: None,
        public_key_pem: FORMATION_RELEASE_KEY_2,
    },
];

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

    /// Canon's release keys.
    #[must_use]
    pub fn canon() -> Self {
        Self { keys: CANON }
    }

    /// Scribe's release keys.
    #[must_use]
    pub fn scribe() -> Self {
        Self { keys: SCRIBE }
    }

    /// Formation's release keys.
    #[must_use]
    pub fn formation() -> Self {
        Self { keys: FORMATION }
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
