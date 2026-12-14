//! Public GitHub Releases metadata for desktop update checks.
//!
//! The client asks only for published release JSON. No token, no private API,
//! and no download of the installer from this module — the app opens the
//! release page when an update is available.

use reqwest::blocking::Client;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, USER_AGENT};
use serde::Deserialize;
use std::cmp::Ordering;
use std::time::Duration;

use crate::error::DropError;

/// Same workspace version as `clients/Cargo.toml`.
pub const PACKAGE_VERSION: &str = env!("CARGO_PKG_VERSION");

const OWNER: &str = "KmanK10";
const REPO: &str = "Drop";
const LATEST_URL: &str = "https://api.github.com/repos/KmanK10/Drop/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestRelease {
    /// Tag as published, for example `v1.0.0`.
    pub tag: String,
    /// Tag without a leading `v`, for display and comparison.
    pub version: String,
    /// Browser page for that release.
    pub html_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheck {
    UpToDate { current: String },
    Available { current: String, latest: LatestRelease },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

impl Version {
    fn parse(text: &str) -> Option<Self> {
        let trimmed = text.trim().trim_start_matches(['v', 'V']);
        let mut parts = trimmed.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next().unwrap_or("0").parse().ok()?;
        let patch = parts
            .next()
            .unwrap_or("0")
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap_or("0")
            .parse()
            .ok()?;
        Some(Self { major, minor, patch })
    }
}

/// Strip a leading `v` and keep the rest for display.
pub fn normalize_version(tag: &str) -> String {
    tag.trim().trim_start_matches(['v', 'V']).trim().to_string()
}

/// True when `remote` is a higher semver than `current`.
pub fn is_newer(remote: &str, current: &str) -> bool {
    match (Version::parse(remote), Version::parse(current)) {
        (Some(remote), Some(current)) => remote.cmp(&current) == Ordering::Greater,
        _ => false,
    }
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    draft: bool,
    prerelease: bool,
}

/// Parse the GitHub Releases JSON body for `/releases/latest`.
pub fn parse_latest_release(body: &str) -> Result<LatestRelease, DropError> {
    let release: GithubRelease =
        serde_json::from_str(body).map_err(|_| DropError::Message("Couldn't read the release list.".into()))?;
    if release.draft || release.prerelease {
        return Err(DropError::Message("The latest release is not ready yet.".into()));
    }
    let version = normalize_version(&release.tag_name);
    if Version::parse(&version).is_none() {
        return Err(DropError::Message("That release tag is not a version number.".into()));
    }
    if !release.html_url.starts_with("https://github.com/") {
        return Err(DropError::Message("That release page is not on GitHub.".into()));
    }
    Ok(LatestRelease {
        tag: release.tag_name,
        version,
        html_url: release.html_url,
    })
}

/// Compare `current` to the latest published GitHub release for Drop.
pub fn check_for_update(current: &str) -> Result<UpdateCheck, DropError> {
    let body = fetch_latest_json()?;
    let latest = parse_latest_release(&body)?;
    let current = normalize_version(current);
    if is_newer(&latest.version, &current) {
        Ok(UpdateCheck::Available { current, latest })
    } else {
        Ok(UpdateCheck::UpToDate { current })
    }
}

fn fetch_latest_json() -> Result<String, DropError> {
    let mut headers = HeaderMap::new();
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/vnd.github+json"),
    );
    headers.insert(
        USER_AGENT,
        HeaderValue::from_str(&format!("Drop/{PACKAGE_VERSION}"))
            .map_err(|_| DropError::Message("Couldn't build the update request.".into()))?,
    );
    let client = Client::builder()
        .default_headers(headers)
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|_| DropError::Network)?;
    let response = client
        .get(LATEST_URL)
        .send()
        .map_err(|_| DropError::Network)?;
    if !response.status().is_success() {
        return Err(DropError::Message(format!(
            "GitHub returned {} while checking for updates.",
            response.status()
        )));
    }
    response.text().map_err(|_| DropError::Network)
}

/// Owner/repo used for the public Releases API.
pub fn release_repo() -> (&'static str, &'static str) {
    (OWNER, REPO)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_strips_a_leading_v() {
        assert_eq!(normalize_version("v1.0.0"), "1.0.0");
        assert_eq!(normalize_version("1.2.3"), "1.2.3");
        assert_eq!(normalize_version(" V2.0 "), "2.0");
    }

    #[test]
    fn newer_versions_compare_as_semver() {
        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("v1.1.0", "1.0.9"));
        assert!(is_newer("2.0.0", "1.9.9"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("1.0.0", "1.0.1"));
        assert!(!is_newer("not-a-version", "1.0.0"));
        assert!(is_newer("1.2", "1.1.9"));
        assert!(is_newer("1.0.4", "1.0.3"));
        assert!(is_newer("v1.0.4", "1.0.3"));
        assert!(!is_newer("1.0.4", "1.0.4"));
        assert!(!is_newer("1.0.3", "v1.0.4"));
    }

    #[test]
    fn published_one_oh_four_is_an_update_for_one_oh_three() {
        let latest = parse_latest_release(
            r#"{
              "tag_name": "v1.0.4",
              "html_url": "https://github.com/KmanK10/Drop/releases/tag/v1.0.4",
              "draft": false,
              "prerelease": false
            }"#,
        )
        .unwrap();
        assert_eq!(latest.version, "1.0.4");
        assert_eq!(latest.tag, "v1.0.4");
        assert!(is_newer(&latest.version, "1.0.3"));
        assert!(!is_newer(&latest.version, PACKAGE_VERSION));
        assert_eq!(PACKAGE_VERSION, "1.0.4");
    }

    #[test]
    fn parse_rejects_drafts_and_odd_urls() {
        let ok = parse_latest_release(
            r#"{
              "tag_name": "v1.0.1",
              "html_url": "https://github.com/KmanK10/Drop/releases/tag/v1.0.1",
              "draft": false,
              "prerelease": false
            }"#,
        )
        .unwrap();
        assert_eq!(ok.version, "1.0.1");
        assert_eq!(ok.tag, "v1.0.1");

        assert!(parse_latest_release(
            r#"{
              "tag_name": "v1.0.1",
              "html_url": "https://github.com/KmanK10/Drop/releases/tag/v1.0.1",
              "draft": true,
              "prerelease": false
            }"#
        )
        .is_err());
        assert!(parse_latest_release(
            r#"{
              "tag_name": "v1.0.1",
              "html_url": "http://example.com/releases",
              "draft": false,
              "prerelease": false
            }"#
        )
        .is_err());
    }

    #[test]
    fn package_version_parses() {
        assert!(Version::parse(PACKAGE_VERSION).is_some());
        let (owner, repo) = release_repo();
        assert_eq!(owner, "KmanK10");
        assert_eq!(repo, "Drop");
    }
}
