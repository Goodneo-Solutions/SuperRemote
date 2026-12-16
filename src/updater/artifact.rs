use crate::{
    update_metadata::{UpdateArtifactQuery, VerifiedUpdateArtifact, UPDATE_ARTIFACT_PREFIX, UPDATE_LIST_URL},
};
use hbb_common::{bail, ResultType};
use std::{
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

lazy_static::lazy_static! {
    static ref VERIFIED_UPDATE_ARTIFACT: Mutex<Option<VerifiedUpdateArtifact>> = Mutex::new(None);
}

pub(crate) fn current_update_platform() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "windows"
    }
    #[cfg(target_os = "macos")]
    {
        "macos"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::env::consts::OS
    }
}

pub(crate) fn current_update_arch() -> &'static str {
    #[cfg(all(target_os = "windows", not(feature = "flutter")))]
    {
        "x86"
    }
    #[cfg(not(all(target_os = "windows", not(feature = "flutter"))))]
    {
        std::env::consts::ARCH
    }
}

pub(crate) fn current_update_format(update_msi: bool) -> &'static str {
    #[cfg(any(
        not(target_os = "windows"),
        all(target_os = "windows", not(feature = "flutter"))
    ))]
    let _ = update_msi;
    #[cfg(all(target_os = "windows", feature = "flutter"))]
    {
        if update_msi {
            return "msi";
        }
        "exe"
    }
    #[cfg(all(target_os = "windows", not(feature = "flutter")))]
    {
        "exe"
    }
    #[cfg(target_os = "macos")]
    {
        "dmg"
    }
    // SuperRemote (SRM42): Linux updates the download center's .deb, only where it was installed
    // from one (decided before installing, `platform::linux::installed_from_deb`).
    #[cfg(target_os = "linux")]
    {
        "deb"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        "unknown"
    }
}

pub fn current_update_artifact_query(update_msi: bool) -> UpdateArtifactQuery<'static> {
    UpdateArtifactQuery {
        platform: current_update_platform(),
        arch: current_update_arch(),
        format: current_update_format(update_msi),
    }
}

pub fn verified_update_artifact_for_release_page_url(
    release_page_url: &str,
    query: UpdateArtifactQuery<'_>,
) -> ResultType<VerifiedUpdateArtifact> {
    let artifact = verified_update_artifact_from_release_page_url(release_page_url, &query)?;
    *VERIFIED_UPDATE_ARTIFACT.lock().unwrap() = Some(artifact.clone());
    Ok(artifact)
}

pub fn verified_update_artifact_for_download_url(
    download_url: &str,
) -> ResultType<VerifiedUpdateArtifact> {
    VERIFIED_UPDATE_ARTIFACT
        .lock()
        .unwrap()
        .as_ref()
        .filter(|artifact| artifact.url == download_url)
        .cloned()
        .ok_or_else(|| hbb_common::anyhow::anyhow!("update artifact was not verified"))
}

/// The download center's list, checked (SRM42): `update_url` is the list's address, the only one
/// an app asks, never one a server or a setting names.
pub(super) fn verified_update_artifact_from_release_page_url(
    update_url: &str,
    query: &UpdateArtifactQuery<'_>,
) -> ResultType<VerifiedUpdateArtifact> {
    if update_url != UPDATE_LIST_URL {
        bail!("Update list address is not the download center's: {}", update_url);
    }
    crate::update_metadata::fetch_verified_update(*query)
}

/// Where a download of `url` is kept: only an artifact directly under the download center's
/// address (SRM42), named as it is there.
pub fn get_update_download_file_from_url(url: &str) -> Option<PathBuf> {
    let parsed = url::Url::parse(url).ok()?;
    let filename = url.strip_prefix(UPDATE_ARTIFACT_PREFIX)?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !is_plain_update_filename(filename)
    {
        return None;
    }
    Some(std::env::temp_dir().join(filename))
}

fn is_plain_update_filename(filename: &str) -> bool {
    if filename.is_empty()
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains(':')
    {
        return false;
    }

    let mut components = Path::new(filename).components();
    matches!(
        components.next(),
        Some(Component::Normal(name)) if name.to_str() == Some(filename)
    ) && components.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_download_file_accepts_the_download_center_artifacts() {
        let file = get_update_download_file_from_url(
            "https://admin.superroute.ca/downloads/superremote/SuperRemote-0.6.0-windows-x64.exe",
        )
        .expect("valid download center artifact URL");
        assert_eq!(file.file_name().and_then(|name| name.to_str()), Some("SuperRemote-0.6.0-windows-x64.exe"));
    }

    #[test]
    fn update_download_file_rejects_untrusted_or_malformed_urls() {
        for url in [
            "http://admin.superroute.ca/downloads/superremote/SuperRemote.exe",
            "https://example.com/downloads/superremote/SuperRemote.exe",
            "https://github.com/rustdesk/rustdesk/releases/download/1.4.6/rustdesk.exe",
            "https://admin.superroute.ca/downloads/superremote/",
            "https://admin.superroute.ca/downloads/superremote/nested/SuperRemote.exe",
            "https://admin.superroute.ca/downloads/superremote/C:SuperRemote.exe",
            "https://admin.superroute.ca/downloads/superremote/SuperRemote.exe?download=1",
            "https://admin.superroute.ca/downloads/superremote/SuperRemote.exe#download",
            "https://admin.superroute.ca:443/downloads/superremote/SuperRemote.exe",
            "not a url",
        ] {
            assert!(get_update_download_file_from_url(url).is_none(), "{url}");
        }
    }

    #[test]
    fn only_the_download_center_list_is_asked() {
        let query = UpdateArtifactQuery { platform: "windows", arch: "x86_64", format: "exe" };
        assert!(verified_update_artifact_from_release_page_url(
            "https://github.com/rustdesk/rustdesk/releases/tag/1.4.6",
            &query
        )
        .is_err());
    }
}
