//! SuperRemote: the update list of the Superroute download center (docs/DESIGN.md SRM42, §3.13).
//!
//! RustDesk's signed metadata, kept in shape, but signed twice (Ed25519 and ML-DSA-65, both
//! required, `hbb_common::update_sign`) with SuperRemote's own key, its artifacts only on the
//! download center, and its version only ever higher than the running one.

use hbb_common::{
    anyhow::{anyhow, Context},
    update_sign::{verify_list, TrustedKey},
    ResultType,
};
use serde_derive::Deserialize;

mod artifact;

#[cfg(target_os = "macos")]
mod offline;

use artifact::{validate_artifact, validate_artifact_file_name, ArtifactUrlPolicy};

#[cfg(target_os = "macos")]
pub(crate) use offline::{verify_offline_update_metadata, OfflineUpdateMetadataRequirements};

/// The one address an app asks: a plain GET, nothing about the machine.
pub(crate) const UPDATE_LIST_URL: &str = "https://admin.superroute.ca/downloads/superremote/update.json";
/// Every artifact the list names lies directly under this address.
pub(crate) const UPDATE_ARTIFACT_PREFIX: &str = "https://admin.superroute.ca/downloads/superremote/";

const UPDATE_APP: &str = "superremote";
pub(crate) const PUBLIC_UPDATE_PACKAGE_ID: &str = "superremote";
const METADATA_SCHEMA_VERSION: u32 = 1;
const NOT_NEWER: &str = "update metadata version is not newer than the running version";

/// The keys the app is built with. A new key is added here one release before the list is
/// signed by it.
pub(crate) const TRUSTED_UPDATE_KEYS: &[TrustedKey] = &[TrustedKey {
    key_id: "2026-12-superremote-update",
    ed25519: *include_bytes!("../res/update-keys/ed25519.pub"),
    ml_dsa_65: include_bytes!("../res/update-keys/ml-dsa-65.pub"),
}];

#[derive(Deserialize)]
struct UpdateMetadata {
    schema_version: u32,
    app: String,
    package_id: String,
    version: String,
    release_id: String,
    #[serde(rename = "published_at")]
    _published_at: String,
    signature_key_id: String,
    artifacts: Vec<UpdateArtifact>,
}

#[derive(Deserialize)]
struct UpdateArtifact {
    platform: String,
    arch: String,
    format: String,
    url: String,
    file_name: String,
    size: u64,
    sha256: String,
}

#[derive(Clone, Copy)]
pub(crate) struct UpdateArtifactQuery<'a> {
    pub platform: &'a str,
    pub arch: &'a str,
    pub format: &'a str,
}

/// What the list of the download center must say for this app to take it.
#[derive(Clone, Copy)]
pub(crate) struct UpdateMetadataRequirements<'a> {
    /// The running version: the list's must be higher.
    pub newer_than: &'a str,
    pub expected_artifact_url_prefix: &'a str,
    pub artifact: UpdateArtifactQuery<'a>,
}

#[derive(Clone)]
pub(crate) struct VerifiedUpdateArtifact {
    pub version: String,
    pub url: String,
    #[allow(dead_code)]
    pub file_name: String,
    pub size: u64,
    pub sha256: String,
}

struct VerificationOptions<'a> {
    requirements: MetadataRequirements<'a>,
    expected_package_id: &'a str,
    artifact_url_policy: ArtifactUrlPolicy<'a>,
    trusted_keys: &'a [TrustedKey],
}

#[derive(Clone, Copy)]
enum VersionRule<'a> {
    /// The download center's list: higher than the running version, never the same or lower.
    NewerThan(&'a str),
    /// An update file a person hands the app (macOS `--update`): the version its release names.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Exact { version: &'a str, release_id: &'a str },
}

#[derive(Clone, Copy)]
struct MetadataRequirements<'a> {
    version: VersionRule<'a>,
    artifact: UpdateArtifactQuery<'a>,
}

fn verify_update_metadata_with_options(
    metadata_bytes: &[u8],
    signature_bytes: &[u8],
    options: VerificationOptions<'_>,
) -> ResultType<VerifiedUpdateArtifact> {
    let key_id = verify_list(metadata_bytes, signature_bytes, options.trusted_keys).map_err(|e| anyhow!(e))?;
    let metadata: UpdateMetadata =
        serde_json::from_slice(metadata_bytes).context("invalid update metadata JSON")?;
    validate_metadata(&metadata, key_id, &options)?;
    let artifact = select_artifact(&metadata, &options.requirements.artifact)?;
    validate_artifact(artifact, options.artifact_url_policy)?;
    Ok(VerifiedUpdateArtifact {
        version: metadata.version.clone(),
        url: artifact.url.clone(),
        file_name: artifact.file_name.clone(),
        size: artifact.size,
        sha256: artifact.sha256.clone(),
    })
}

pub(crate) fn verify_update_metadata(
    metadata_bytes: &[u8],
    signature_bytes: &[u8],
    requirements: UpdateMetadataRequirements<'_>,
) -> ResultType<VerifiedUpdateArtifact> {
    verify_update_metadata_with_options(
        metadata_bytes,
        signature_bytes,
        VerificationOptions {
            requirements: MetadataRequirements {
                version: VersionRule::NewerThan(requirements.newer_than),
                artifact: requirements.artifact,
            },
            expected_package_id: PUBLIC_UPDATE_PACKAGE_ID,
            artifact_url_policy: ArtifactUrlPolicy::ExactPrefix(requirements.expected_artifact_url_prefix),
            trusted_keys: TRUSTED_UPDATE_KEYS,
        },
    )
}

/// A stable version `x.y.z` of plain numbers.
fn stable_version_number(version: &str) -> Option<i64> {
    let segments = version.split('.').collect::<Vec<_>>();
    if segments.len() != 3
        || segments.iter().any(|s| s.is_empty() || !s.chars().all(|c| c.is_ascii_digit()) || s.parse::<u16>().is_err())
    {
        return None;
    }
    Some(hbb_common::get_version_number(version))
}

fn validate_metadata(metadata: &UpdateMetadata, key_id: &str, options: &VerificationOptions<'_>) -> ResultType<()> {
    if metadata.schema_version != METADATA_SCHEMA_VERSION {
        return Err(anyhow!("unsupported update metadata schema version"));
    }
    if metadata.signature_key_id != key_id {
        return Err(anyhow!("update metadata signature key id mismatch"));
    }
    if metadata.app != UPDATE_APP {
        return Err(anyhow!("update metadata app mismatch"));
    }
    if metadata.package_id != options.expected_package_id {
        return Err(anyhow!("update metadata package id is not allowed"));
    }
    let listed = stable_version_number(&metadata.version).ok_or_else(|| anyhow!("update metadata version is not a stable version"))?;
    match options.requirements.version {
        VersionRule::NewerThan(running) => {
            if listed <= hbb_common::get_version_number(running) {
                return Err(anyhow!(NOT_NEWER));
            }
        }
        VersionRule::Exact { version, release_id } => {
            if metadata.version != version {
                return Err(anyhow!("update metadata version mismatch"));
            }
            if metadata.release_id != release_id {
                return Err(anyhow!("update metadata release id mismatch"));
            }
        }
    }
    for artifact in &metadata.artifacts {
        validate_artifact_file_name(&artifact.file_name)?;
    }
    Ok(())
}

fn select_artifact<'a>(metadata: &'a UpdateMetadata, query: &UpdateArtifactQuery<'_>) -> ResultType<&'a UpdateArtifact> {
    let mut matches = metadata
        .artifacts
        .iter()
        .filter(|artifact| artifact.platform == query.platform && artifact.arch == query.arch && artifact.format == query.format);
    let artifact = matches.next().ok_or_else(|| anyhow!("matching update artifact not found"))?;
    if matches.next().is_some() {
        return Err(anyhow!("multiple matching update artifacts found"));
    }
    Ok(artifact)
}

const LIST_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const LIST_MAX_BYTES: u64 = 1024 * 1024;

/// The download center's list and its signatures, fetched and checked: the artifact of `query`
/// when the list is newer than this app, an error otherwise (also "not newer").
pub(crate) fn fetch_verified_update(query: UpdateArtifactQuery<'_>) -> ResultType<VerifiedUpdateArtifact> {
    let list = fetch_limited(UPDATE_LIST_URL)?;
    let signature = fetch_limited(&format!("{UPDATE_LIST_URL}.sig"))?;
    verify_update_metadata(
        &list,
        &signature,
        UpdateMetadataRequirements {
            newer_than: crate::common::PRODUCT_VERSION,
            expected_artifact_url_prefix: UPDATE_ARTIFACT_PREFIX,
            artifact: query,
        },
    )
}

/// Whether an error of `fetch_verified_update` only says the list holds nothing newer.
pub(crate) fn is_not_newer(error: &hbb_common::anyhow::Error) -> bool {
    error.to_string() == NOT_NEWER
}

fn fetch_limited(url: &str) -> ResultType<Vec<u8>> {
    use std::io::Read;
    let client = crate::hbbs_http::create_http_client_with_url_strict(url)?;
    let response = client.get(url).timeout(LIST_REQUEST_TIMEOUT).send()?;
    if !response.status().is_success() {
        return Err(anyhow!("Failed to download the update list: {}", response.status()));
    }
    let mut bytes = Vec::new();
    response.take(LIST_MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIST_MAX_BYTES {
        return Err(anyhow!("The update list exceeds {LIST_MAX_BYTES} bytes"));
    }
    Ok(bytes)
}

#[cfg(test)]
#[path = "update_metadata_tests.rs"]
mod tests;
