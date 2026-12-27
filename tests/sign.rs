use seekr_engine::sign;

// A throwaway key, only for these tests. It is NOT the release key.
const TEST_KEY: &str = "0101010101010101010101010101010101010101010101010101010101010101";

#[test]
fn signed_data_verifies_and_changes_are_refused() {
    let pk = sign::public_key_of(TEST_KEY).unwrap();
    let data = b"MZ pretend this is seekr.exe";
    let sig = sign::sign(TEST_KEY, data).unwrap();
    assert!(sign::verify_with(&pk, data, &sig).is_ok());
    assert!(sign::verify_with(&pk, data, &format!("{sig}\n")).is_ok(), "trailing newline is fine");
    let mut altered = data.to_vec();
    altered[3] ^= 1;
    assert!(sign::verify_with(&pk, &altered, &sig).is_err(), "altered file must be refused");
    let other = sign::sign("0202020202020202020202020202020202020202020202020202020202020202", data).unwrap();
    assert!(sign::verify_with(&pk, data, &other).is_err(), "signature from another key must be refused");
}

#[test]
fn bad_signature_text_is_refused() {
    let pk = sign::public_key_of(TEST_KEY).unwrap();
    for bad in ["", "zz", "abcd", &"0".repeat(128), &"é".repeat(64)] {
        assert!(sign::verify_with(&pk, b"x", bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_app_refuses_anything_not_signed_by_the_release_key() {
    let sig = sign::sign(TEST_KEY, b"x").unwrap();
    assert!(sign::verify(b"x", &sig).is_err());
    assert!(sign::verify(b"x", "").is_err());
}

#[test]
fn the_built_in_public_key_is_valid() {
    assert!(sign::verify_with(sign::PUBLIC_KEY_HEX, b"x", &"0".repeat(128)).unwrap_err().contains("does not match"));
}
