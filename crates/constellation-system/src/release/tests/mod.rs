//! Release checks against published Orbit and Scribe lists, a test key and Formation's pinned keys.

use rsa::PrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey as _;
use rsa::sha2::Sha256;
use rsa::signature::{SignatureEncoding as _, Signer as _};
use time::macros::date;

use super::{FORMATION, ReleaseKey, ReleaseKeys, checksum_for};

const TEST_PUBLIC: &str = include_str!("../../../testdata/test-release-key.pub.pem");

const TEST_PRIVATE: &str = include_str!("../../../testdata/test-release-key.pem");

const ORBIT_LIST: &[u8] = include_bytes!("../../../testdata/orbit-0.60.0-checksums.txt");

const ORBIT_SIG: &[u8] = include_bytes!("../../../testdata/orbit-0.60.0-checksums.txt.sig");

const TEST_KEY: ReleaseKey = ReleaseKey {
    id: "test",
    not_after: "2030-01-01",
    revoked_at: None,
    public_key_pem: TEST_PUBLIC,
};

const REVOKED: &[ReleaseKey] = &[ReleaseKey {
    revoked_at: Some("2026-01-01"),
    ..TEST_KEY
}];

const TEST_KEYS: &[ReleaseKey] = &[TEST_KEY];

fn sign(list: &[u8]) -> Vec<u8> {
    let key = PrivateKey::from_pkcs8_pem(TEST_PRIVATE).unwrap();
    SigningKey::<Sha256>::new(key).sign(list).to_vec()
}

#[test]
fn orbit_s_real_release_list_verifies_with_the_compiled_in_key() {
    let key = ReleaseKeys::orbit()
        .verify(
            "orbit-checksums.txt",
            ORBIT_LIST,
            ORBIT_SIG,
            date!(2026 - 12 - 12),
        )
        .unwrap();
    assert_eq!(key, "orbit-release-key-3");
}

fn sha256_hex(bytes: &[u8]) -> String {
    use rsa::sha2::Digest as _;

    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn scribe_pins_only_the_approved_public_key_file() {
    let [key] = super::SCRIBE else {
        panic!("Scribe must trust exactly one release key");
    };
    assert_eq!(
        sha256_hex(key.public_key_pem.as_bytes()),
        "3b6b19fe1a64721a315bbea32a399e46aebc7f4bf1d08f887d380ad60b43829a"
    );
}

#[test]
fn scribe_accepts_the_list_signed_by_key_2() {
    let key = ReleaseKeys::scribe()
        .verify(
            "scribe-checksums.txt",
            include_bytes!("../../../testdata/scribe-0.10.0-checksums.txt"),
            include_bytes!("../../../testdata/scribe-0.10.0-checksums.txt.sig"),
            date!(2026 - 12 - 28),
        )
        .unwrap();
    assert_eq!(key, "scribe-release-key-2");
}

#[test]
fn scribe_refuses_the_list_signed_by_key_1() {
    let error = ReleaseKeys::scribe()
        .verify(
            "scribe-checksums.txt",
            include_bytes!("../../../testdata/scribe-0.7.2-checksums.txt"),
            include_bytes!("../../../testdata/scribe-0.7.2-checksums.txt.sig"),
            date!(2026 - 12 - 28),
        )
        .unwrap_err();
    assert_eq!(error.code(), "signature_invalid");
}

#[test]
fn a_changed_byte_in_the_list_fails() {
    let mut list = ORBIT_LIST.to_vec();
    list[0] ^= 1;
    let err = ReleaseKeys::orbit()
        .verify(
            "orbit-checksums.txt",
            &list,
            ORBIT_SIG,
            date!(2026 - 12 - 12),
        )
        .unwrap_err();
    assert_eq!(err.code(), "signature_invalid");
}

#[test]
fn a_key_past_its_last_day_or_revoked_is_refused_by_name() {
    let list = b"abc  orbit.tar.gz\n";
    let signature = sign(list);
    let keys = ReleaseKeys::of(TEST_KEYS);
    assert_eq!(
        keys.verify("l", list, &signature, date!(2030 - 01 - 01))
            .unwrap(),
        "test"
    );
    let expired = keys
        .verify("l", list, &signature, date!(2030 - 01 - 02))
        .unwrap_err();
    assert_eq!(expired.code(), "signature_key_untrusted");
    let revoked = ReleaseKeys::of(REVOKED)
        .verify("l", list, &signature, date!(2026 - 06 - 01))
        .unwrap_err();
    assert_eq!(revoked.code(), "signature_key_untrusted");
    assert!(
        revoked.to_string().contains("revoked 2026-01-01"),
        "{revoked}"
    );
}

#[test]
fn a_signature_by_another_key_is_not_trusted() {
    let list = b"abc  orbit.tar.gz\n";
    let err = ReleaseKeys::of(super::ORBIT)
        .verify("l", list, &sign(list), date!(2026 - 06 - 01))
        .unwrap_err();
    assert_eq!(err.code(), "signature_invalid");
}

#[test]
fn checksum_for_finds_bare_and_path_qualified_entries() {
    let list = std::str::from_utf8(ORBIT_LIST).unwrap();
    assert_eq!(
        checksum_for(list, "orbit-aarch64-apple-darwin.tar.gz").as_deref(),
        Some("1fc65f1fd0c765b8a1d3f55860aaf2927f3a3c95b78fb358dff14b157289fdd0")
    );
    let qualified = format!("{}  ./dist/x.tar.gz\n", "AB".repeat(32));
    assert_eq!(checksum_for(&qualified, "x.tar.gz"), Some("ab".repeat(32)));
    assert_eq!(checksum_for(&qualified, "y.tar.gz"), None);
    assert_eq!(checksum_for("nothex  x.tar.gz", "x.tar.gz"), None);
}

#[test]
fn formation_trusts_both_its_published_keys_by_fingerprint() {
    use rsa::pkcs8::{DecodePublicKey as _, EncodePublicKey as _};

    let published = [
        (
            "formation-release-key-1",
            "ae30be8ba059e1c2975d8a2de5439c0e41850a0022193656060137bea084bd06",
        ),
        (
            "formation-release-key-2",
            "5dcd1704b271140cff6995995bac8cb2753e5d512f1b60bf94c3c609ce1e80c7",
        ),
    ];
    let compiled: Vec<(&str, String)> = FORMATION
        .iter()
        .map(|key| {
            let der = rsa::PublicKey::from_public_key_pem(key.public_key_pem)
                .unwrap()
                .to_public_key_der()
                .unwrap();
            (key.id, sha256_hex(der.as_bytes()))
        })
        .collect();
    let expected: Vec<(&str, String)> = published
        .iter()
        .map(|(id, hex)| (*id, (*hex).to_owned()))
        .collect();
    assert_eq!(compiled, expected);
}
