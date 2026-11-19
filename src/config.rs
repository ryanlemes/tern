mod reload;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::{
    APP_ID, CHROME_ID,
    routing::{Router, Rule, Target, UrlPattern, normalize_host},
};

pub use reload::ConfigStore;
pub const EXAMPLE: &str = include_str!("../config.example.toml");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    fallback: String,
    targets: BTreeMap<String, TargetConfig>,
    #[serde(default)]
    rules: Vec<RuleConfig>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TargetConfig {
    bundle_id: String,
    profile: Option<String>,
    #[serde(default)]
    incognito: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleConfig {
    name: Option<String>,
    target: String,
    host: Option<String>,
    #[serde(default)]
    include_subdomains: bool,
    url_pattern: Option<String>,
    source_app: Option<String>,
}

pub fn default_path() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").context("HOME is not set; pass --config <path>")?;
    Ok(PathBuf::from(home).join(".config/tern/config.toml"))
}

pub fn read(path: &Path) -> Result<Router> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("Cannot read {}", path.display()))?;
    parse(&text)
}

fn valid_bundle_id(id: &str) -> bool {
    id.contains('.')
        && id.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

pub fn parse(text: &str) -> Result<Router> {
    let config: Config = toml::from_str(text).context("Invalid TOML configuration")?;
    ensure!(
        !config.targets.is_empty(),
        "At least one target is required"
    );
    ensure!(
        config.targets.contains_key(&config.fallback),
        "Fallback references an unknown target"
    );
    let mut targets = BTreeMap::new();
    for (name, raw) in config.targets {
        ensure!(!name.trim().is_empty(), "Target name must not be empty");
        ensure!(
            valid_bundle_id(&raw.bundle_id),
            "Target {name}: invalid bundle_id"
        );
        ensure!(
            !raw.bundle_id.eq_ignore_ascii_case(APP_ID),
            "Target {name}: Tern cannot route to itself"
        );
        ensure!(
            !(raw.profile.is_some() || raw.incognito) || raw.bundle_id == CHROME_ID,
            "Target {name}: profiles and incognito are supported only for Google Chrome"
        );
        if let Some(profile) = &raw.profile {
            ensure!(
                !profile.trim().is_empty()
                    && !matches!(profile.as_str(), "." | "..")
                    && !profile
                        .chars()
                        .any(|c| c.is_control() || matches!(c, '/' | '\\')),
                "Target {name}: profile must be a Chrome profile directory name, not a path"
            );
        }
        targets.insert(
            name,
            Target {
                bundle_id: raw.bundle_id,
                profile: raw.profile,
                incognito: raw.incognito,
            },
        );
    }
    let mut rules = Vec::new();
    for (i, raw) in config.rules.into_iter().enumerate() {
        let name = raw.name.unwrap_or_else(|| format!("Rule {}", i + 1));
        ensure!(!name.trim().is_empty(), "Rule name must not be empty");
        ensure!(
            targets.contains_key(&raw.target),
            "{name}: references an unknown target"
        );
        ensure!(
            raw.host.is_some() || raw.url_pattern.is_some() || raw.source_app.is_some(),
            "{name}: at least one match condition is required; use fallback for unmatched links"
        );
        ensure!(
            !raw.include_subdomains || raw.host.is_some(),
            "{name}: include_subdomains requires host"
        );
        let host = raw
            .host
            .as_deref()
            .map(|host| parse_host(host, raw.include_subdomains))
            .transpose()
            .with_context(|| format!("{name}: invalid host"))?;
        if let Some(source) = &raw.source_app {
            ensure!(
                valid_bundle_id(source),
                "{name}: invalid source_app bundle ID"
            );
        }
        let url_pattern = raw
            .url_pattern
            .map(|pattern| UrlPattern::compile(&pattern).map_err(anyhow::Error::msg))
            .transpose()
            .with_context(|| format!("{name}: invalid URL pattern"))?;
        rules.push(Rule {
            name,
            target: raw.target,
            host,
            include_subdomains: raw.include_subdomains,
            url_pattern,
            source_app: raw.source_app,
        });
    }
    Ok(Router::new(targets, config.fallback, rules))
}

fn parse_host(host: &str, include_subdomains: bool) -> Result<String> {
    ensure!(
        !host.is_empty()
            && !host
                .chars()
                .any(|c| { c.is_whitespace() || matches!(c, '/' | '?' | '#' | '@' | '*' | '\\') })
            && (!host.contains(':') || (host.starts_with('[') && host.ends_with(']'))),
        "Expected a hostname without a scheme, port, path, or wildcard"
    );
    let host = url::Host::parse(host)?;
    if let url::Host::Domain(domain) = host {
        let host = normalize_host(&domain);
        ensure!(
            !host.is_empty() && !host.split('.').any(str::is_empty),
            "Expected a nonempty hostname without empty labels"
        );
        return Ok(host);
    }
    ensure!(!include_subdomains, "IP hosts cannot include subdomains");
    Ok(host.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SAFARI_ID, routing::Request};

    #[test]
    fn starter_configuration_routes_work_and_private_links() {
        let router = parse(EXAMPLE).unwrap();
        let work = Request::parse("https://github.com/zed-industries/zed", None).unwrap();
        assert_eq!(router.route(&work).target_name, "work");
        let private = Request::parse("https://private.example.com/", None).unwrap();
        assert!(router.route(&private).target.incognito);
        assert_eq!(
            router
                .route(&Request::parse("https://apple.com", None).unwrap())
                .target
                .bundle_id,
            SAFARI_ID
        );
    }

    #[test]
    fn rejects_unknown_fields_and_invalid_references() {
        for text in [
            EXAMPLE.replace("fallback = \"safari\"", "fallback = \"missing\""),
            EXAMPLE.replace("incognito = true", "incognitto = true"),
            EXAMPLE.replace("target = \"work\"", "target = \"missing\""),
            EXAMPLE.replace(SAFARI_ID, APP_ID),
            EXAMPLE.replace("com.google.Chrome", "org.mozilla.firefox"),
            EXAMPLE.replace("Profile 1", "../Profile 1"),
            EXAMPLE.replace(
                "host = \"github.com\"",
                "host = \"https://github.com/path\"",
            ),
            EXAMPLE.replace("host = \"github.com\"", "include_subdomains = true"),
        ] {
            assert!(parse(&text).is_err(), "Should reject: {text}");
        }
    }

    #[test]
    fn canonicalizes_international_and_uppercase_hosts() {
        let text = EXAMPLE.replace("github.com", "BÜCHER.example.");
        let router = parse(&text).unwrap();
        let request = Request::parse("https://bücher.example/", None).unwrap();
        assert_eq!(router.route(&request).target_name, "work");
    }

    #[test]
    fn accepts_ip_hosts_but_rejects_subdomain_matching_for_them() {
        for host in ["127.0.0.1", "[::1]"] {
            let text = EXAMPLE.replace("github.com", host);
            let router = parse(&text).unwrap();
            let url = format!("https://{host}/");
            assert_eq!(
                router
                    .route(&Request::parse(&url, None).unwrap())
                    .target_name,
                "work"
            );
            let text = text.replace(
                &format!("host = \"{host}\""),
                &format!("host = \"{host}\"\ninclude_subdomains = true"),
            );
            assert!(parse(&text).is_err());
        }
    }
}
