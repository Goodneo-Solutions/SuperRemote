use super::*;
use hbb_common::update_sign::{public_keys, sign_list};
use serde_json::{json, Value};

const KEY_ID: &str = "test-superremote-update";
const SEED: [u8; 32] = [42u8; 32];
const SHA256: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const PREFIX: &str = "https://admin.superroute.ca/downloads/superremote/";
const FILE: &str = "SuperRemote-0.6.0-windows-x64.exe";

struct Fixture {
    metadata: Vec<u8>,
    signature: Vec<u8>,
    seed: [u8; 32],
}

fn artifact() -> Value {
    json!({"platform":"windows","arch":"x86_64","format":"exe","url":format!("{PREFIX}{FILE}"),"file_name":FILE,"size":123456,"sha256":SHA256})
}

fn metadata() -> Value {
    json!({"schema_version":1,"app":"superremote","package_id":"superremote","version":"0.6.0","release_id":"0.6.0","published_at":"2026-12-16T00:00:00Z","signature_key_id":KEY_ID,"artifacts":[artifact()]})
}

fn set_value(metadata: &mut Value, key: &str, value: Value, artifact_field: bool) {
    let target = if artifact_field { &mut metadata["artifacts"][0] } else { metadata };
    target.as_object_mut().expect("JSON object").insert(key.to_string(), value);
}

fn sign_with(metadata: Value, key_id: &str, seed: [u8; 32]) -> Fixture {
    let metadata = serde_json::to_vec(&metadata).expect("metadata JSON");
    let signature = sign_list(&seed, key_id, &metadata).expect("signed");
    Fixture { metadata, signature, seed: SEED }
}

fn sign_fixture(metadata: Value, key_id: &str) -> Fixture {
    sign_with(metadata, key_id, SEED)
}

fn valid_fixture() -> Fixture {
    sign_fixture(metadata(), KEY_ID)
}

fn key(fixture: &Fixture) -> TrustedKey {
    let (ed25519, ml_dsa_65) = public_keys(&fixture.seed).expect("public keys");
    TrustedKey { key_id: KEY_ID, ed25519, ml_dsa_65: Box::leak(ml_dsa_65.into_boxed_slice()) }
}

fn query<'a>() -> UpdateArtifactQuery<'a> {
    UpdateArtifactQuery { platform: "windows", arch: "x86_64", format: "exe" }
}

fn verify_running(fixture: &Fixture, running: &str) -> ResultType<VerifiedUpdateArtifact> {
    let trusted_keys = [key(fixture)];
    verify_update_metadata_with_options(
        &fixture.metadata,
        &fixture.signature,
        VerificationOptions {
            requirements: MetadataRequirements { version: VersionRule::NewerThan(running), artifact: query() },
            expected_package_id: PUBLIC_UPDATE_PACKAGE_ID,
            artifact_url_policy: ArtifactUrlPolicy::ExactPrefix(PREFIX),
            trusted_keys: &trusted_keys,
        },
    )
}

fn verify(fixture: &Fixture) -> ResultType<VerifiedUpdateArtifact> {
    verify_running(fixture, "0.5.6")
}

#[test]
fn accepts_a_newer_list_signed_twice_by_the_trusted_key() {
    let artifact = verify(&valid_fixture()).expect("verified artifact");
    assert_eq!(FILE, artifact.file_name);
    assert_eq!(123456, artifact.size);
    assert_eq!(SHA256, artifact.sha256);
    assert_eq!("0.6.0", artifact.version);
}

#[test]
fn never_the_same_or_an_older_version() {
    assert!(verify_running(&valid_fixture(), "0.6.0").is_err());
    assert!(verify_running(&valid_fixture(), "0.6.1").is_err());
    assert!(verify_running(&valid_fixture(), "1.0.0").is_err());
    for version in ["0.6", "0.6.0-beta", "v0.6.0", "0.6.0.1"] {
        let mut m = metadata();
        set_value(&mut m, "version", json!(version), false);
        assert!(verify(&sign_fixture(m, KEY_ID)).is_err(), "{version}");
    }
}

#[test]
fn rejects_a_changed_list_or_signatures_of_another_key() {
    let mut fixture = valid_fixture();
    fixture.metadata.push(b' ');
    assert!(verify(&fixture).is_err());

    // Signed by another seed under the trusted id.
    let other = sign_with(metadata(), KEY_ID, [7u8; 32]);
    assert!(verify(&other).is_err());

    // RustDesk's single Ed25519 signature file.
    let mut fixture = valid_fixture();
    fixture.signature = br#"{"schema_version":1,"algorithm":"ed25519","key_id":"test-superremote-update","signature":"AA=="}"#.to_vec();
    assert!(verify(&fixture).is_err());
}

#[test]
fn rejects_schema_policy_artifact_and_url_mismatches() {
    let cases = [
        ("schema_version", json!(2), false),
        ("app", json!("rustdesk"), false),
        ("package_id", json!("rustdesk"), false),
        ("signature_key_id", json!("different-key"), false),
        ("arch", json!("aarch64"), true),
        ("sha256", json!("not-a-sha256"), true),
        ("url", json!(format!("https://github.com/rustdesk/rustdesk/releases/download/1.4.6/{FILE}")), true),
        ("url", json!(format!("http://admin.superroute.ca/downloads/superremote/{FILE}")), true),
        ("url", json!(format!("{PREFIX}nested/{FILE}")), true),
        ("url", json!(format!("{PREFIX}other.exe")), true),
    ];
    for (key, value, artifact_field) in cases {
        let mut metadata = metadata();
        set_value(&mut metadata, key, value, artifact_field);
        assert!(verify(&sign_fixture(metadata, KEY_ID)).is_err(), "{}", key);
    }
}

#[test]
fn rejects_artifact_file_name_path_components() {
    for file_name in ["", "nested/sr.exe", r"nested\sr.exe", "..", "super remote.exe", "sr*.exe", "sr\n.exe", "süper.exe"] {
        let mut invalid_metadata = metadata();
        invalid_metadata["artifacts"][0]["file_name"] = json!(file_name);
        invalid_metadata["artifacts"][0]["url"] = json!(format!("{PREFIX}{file_name}"));
        let error = verify(&sign_fixture(invalid_metadata, KEY_ID)).err().expect("invalid file name");
        assert_eq!("invalid update artifact file name", error.to_string());
    }
}

#[test]
fn the_app_trusts_the_release_key_only() {
    assert_eq!(1, TRUSTED_UPDATE_KEYS.len());
    let key = &TRUSTED_UPDATE_KEYS[0];
    assert_eq!("2026-12-superremote-update", key.key_id);
    assert_eq!(hbb_common::pq_sign::PUBLIC_KEY_LEN, key.ml_dsa_65.len());
    // A list signed by any other seed is refused under the app's own keys.
    let fixture = sign_fixture(metadata(), "2026-12-superremote-update");
    assert!(verify_update_metadata(
        &fixture.metadata,
        &fixture.signature,
        UpdateMetadataRequirements { newer_than: "0.5.6", expected_artifact_url_prefix: PREFIX, artifact: query() },
    )
    .is_err());
    assert!(UPDATE_LIST_URL.starts_with(UPDATE_ARTIFACT_PREFIX));
}

#[cfg(target_os = "macos")]
#[path = "update_metadata/offline_tests.rs"]
mod offline_tests;
