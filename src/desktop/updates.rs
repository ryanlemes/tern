use std::process::Command;

use anyhow::{Context, Result, bail};
use semver::Version;
use serde::Deserialize;

pub(super) const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://github.com/ryanlemes/tern/releases";
const API: &str = "https://api.github.com/repos/ryanlemes/tern/releases/latest";

#[derive(Debug)]
pub(super) struct Release {
    pub(super) version: Version,
    tag: String,
}

impl Release {
    pub(super) fn url(&self) -> String {
        // The tag has already passed SemVer parsing. Build the URL locally.
        format!("{RELEASES}/tag/{}", self.tag.replace('+', "%2B"))
    }
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

/// Run on a worker thread. Only release metadata is fetched.
pub(super) fn check() -> Result<Option<Release>> {
    let output = Command::new("/usr/bin/curl")
        .args([
            "--disable",
            "--silent",
            "--connect-timeout",
            "5",
            "--max-time",
            "15",
            "--max-filesize",
            "1048576",
            "--header",
            "Accept: application/vnd.github+json",
            "--user-agent",
            concat!("Tern/", env!("CARGO_PKG_VERSION")),
            "--write-out",
            "\n%{http_code}",
            API,
        ])
        .output()
        .context("Could not start the GitHub request")?;
    if !output.status.success() {
        bail!("Could not reach GitHub. Check your connection and try again.");
    }
    let response = std::str::from_utf8(&output.stdout)?;
    let (body, status) = response
        .rsplit_once('\n')
        .context("Missing GitHub response status")?;
    match status {
        "200" => newer_release(body, &Version::parse(CURRENT_VERSION)?),
        "404" => bail!("GitHub has no public stable Tern release to check."),
        _ => bail!("GitHub returned HTTP {status}. Try again later."),
    }
}

fn newer_release(body: &str, current: &Version) -> Result<Option<Release>> {
    let release: GitHubRelease =
        serde_json::from_str(body).context("Invalid GitHub release response")?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let tag = release.tag_name;
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(&tag))
        .context("The GitHub release tag is not a semantic version")?;
    Ok(
        (version.pre.is_empty() && version.cmp_precedence(current).is_gt())
            .then_some(Release { version, tag }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_tag(tag: &str, draft: bool, prerelease: bool) -> Result<Option<Release>> {
        let body = serde_json::json!({
            "tag_name": tag, "draft": draft, "prerelease": prerelease,
            "html_url": "https://example.com/untrusted"
        });
        newer_release(&body.to_string(), &Version::parse("0.9.0").unwrap())
    }

    #[test]
    fn compares_versions_numerically_and_builds_a_trusted_release_link() {
        let release = check_tag("v0.10.0+arm64", false, false).unwrap().unwrap();
        assert_eq!(release.version.minor, 10);
        assert_eq!(release.url(), format!("{RELEASES}/tag/v0.10.0%2Barm64"));
        assert!(check_tag("0.10.0", false, false).unwrap().is_some());
        assert!(check_tag("v0.9.0+rebuild", false, false).unwrap().is_none());
        assert!(check_tag("v0.8.9", false, false).unwrap().is_none());
    }

    #[test]
    fn ignores_drafts_and_prereleases_and_rejects_invalid_tags() {
        assert!(check_tag("v1.0.0", true, false).unwrap().is_none());
        assert!(check_tag("v1.0.0", false, true).unwrap().is_none());
        assert!(check_tag("v1.0.0-rc.1", false, false).unwrap().is_none());
        assert!(check_tag("v1.0.0/other", false, false).is_err());
    }
}
