use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};

use crate::SAFARI_ID;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub bundle_id: String,
    pub profile: Option<String>,
    pub incognito: bool,
}

impl Target {
    pub fn safari() -> Self {
        Self {
            bundle_id: SAFARI_ID.into(),
            profile: None,
            incognito: false,
        }
    }

    pub fn requires_context(&self) -> bool {
        self.profile.is_some() || self.incognito
    }
}

/// A deliberately small glob language: `*`, `?`, and `\` to escape a character.
/// No filesystem path or character-class semantics are applied to URLs.
#[derive(Debug)]
pub(crate) struct UrlPattern(Vec<Token>);

#[derive(Debug)]
enum Token {
    Literal(char),
    Any,
    Star,
}

impl UrlPattern {
    pub(crate) fn compile(pattern: &str) -> Result<Self, &'static str> {
        if pattern.is_empty() {
            return Err("url_pattern must not be empty");
        }
        let mut tokens = Vec::new();
        let mut chars = pattern.chars();
        while let Some(c) = chars.next() {
            tokens.push(match c {
                '*' => Token::Star,
                '?' => Token::Any,
                '\\' => Token::Literal(chars.next().ok_or("url_pattern has a trailing escape")?),
                c => Token::Literal(c),
            });
        }
        Ok(Self(tokens))
    }

    fn matches(&self, text: &str) -> bool {
        // Dynamic programming avoids recursive/exponential wildcard backtracking.
        let chars: Vec<char> = text.chars().collect();
        let mut previous = vec![false; chars.len() + 1];
        let mut next = vec![false; previous.len()];
        previous[0] = true;
        for token in &self.0 {
            next[0] = matches!(token, Token::Star) && previous[0];
            for (i, c) in chars.iter().enumerate() {
                next[i + 1] = match token {
                    Token::Star => previous[i + 1] || next[i],
                    Token::Any => previous[i],
                    Token::Literal(expected) => previous[i] && expected == c,
                };
            }
            std::mem::swap(&mut previous, &mut next);
        }
        previous[chars.len()]
    }
}

#[derive(Debug)]
pub(crate) struct Rule {
    pub name: String,
    pub target: String,
    pub host: Option<String>,
    pub include_subdomains: bool,
    pub url_pattern: Option<UrlPattern>,
    pub source_app: Option<String>,
}

#[derive(Debug)]
pub struct Request<'a> {
    original: &'a str,
    host: String,
    source: Option<&'a str>,
}

impl<'a> Request<'a> {
    /// Validate the URL and extract its canonical host without rewriting the original.
    pub fn parse(original: &'a str, source: Option<&'a str>) -> Result<Self> {
        ensure!(
            !original.chars().any(char::is_control),
            "URL contains control characters"
        );
        let parsed = url::Url::parse(original).map_err(|_| anyhow::anyhow!("Invalid URL"))?;
        ensure!(
            matches!(parsed.scheme(), "http" | "https"),
            "Only HTTP and HTTPS URLs are supported"
        );
        let host = parsed.host_str().context("URL requires a host")?;
        Ok(Self {
            original,
            host: normalize_host(host),
            source,
        })
    }
}

pub(crate) fn normalize_host(host: &str) -> String {
    host.trim_end_matches('.').to_ascii_lowercase()
}

impl Rule {
    fn matches(&self, request: &Request<'_>) -> bool {
        if let Some(host) = &self.host {
            let host_matches = request.host == *host
                || (self.include_subdomains
                    && request
                        .host
                        .strip_suffix(host)
                        .is_some_and(|prefix| prefix.ends_with('.')));
            if !host_matches {
                return false;
            }
        }
        if self
            .source_app
            .as_deref()
            .is_some_and(|source| Some(source) != request.source)
        {
            return false;
        }
        self.url_pattern
            .as_ref()
            .is_none_or(|pattern| pattern.matches(request.original))
    }
}

#[derive(Debug)]
pub struct Router {
    targets: BTreeMap<String, Target>,
    fallback: String,
    rules: Vec<Rule>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision<'a> {
    pub target_name: &'a str,
    pub target: &'a Target,
    pub rule_name: Option<&'a str>,
}

impl Router {
    /// The config parser validates the fallback and rule target references.
    pub(crate) fn new(
        targets: BTreeMap<String, Target>,
        fallback: String,
        rules: Vec<Rule>,
    ) -> Self {
        Self {
            targets,
            fallback,
            rules,
        }
    }

    pub(crate) fn emergency() -> Self {
        Self {
            targets: BTreeMap::from([("safari".into(), Target::safari())]),
            fallback: "safari".into(),
            rules: Vec::new(),
        }
    }

    pub fn targets(&self) -> &BTreeMap<String, Target> {
        &self.targets
    }

    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    pub fn fallback(&self) -> &str {
        &self.fallback
    }

    pub fn route(&self, request: &Request<'_>) -> Decision<'_> {
        let rule = self.rules.iter().find(|rule| rule.matches(request));
        let target_name = rule.map_or(&self.fallback, |rule| &rule.target);
        Decision {
            target_name,
            target: &self.targets[target_name],
            rule_name: rule.map(|rule| rule.name.as_str()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_scheme_and_preserves_original() {
        let original = "HTTPS://EXAMPLE.COM./a%2Fb?q=two%20words#section";
        let request = Request::parse(original, None).unwrap();
        assert_eq!(request.original, original);
        assert_eq!(request.host, "example.com");
        for invalid in [
            "file:///tmp/a",
            "javascript:alert(1)",
            "not a url",
            "https://a.com/\n",
        ] {
            assert!(Request::parse(invalid, None).is_err());
        }
    }

    fn request(host: &str, source: Option<&str>) -> Request<'static> {
        Request {
            original: "https://work.example.com/project/42",
            host: normalize_host(host),
            source: source.map(|s| match s {
                "slack" => "com.tinyspeck.slackmacgap",
                _ => "com.apple.mail",
            }),
        }
    }

    fn rule() -> Rule {
        Rule {
            name: "Work".into(),
            target: "work".into(),
            host: Some("example.com".into()),
            include_subdomains: true,
            url_pattern: None,
            source_app: None,
        }
    }

    #[test]
    fn domain_boundaries_are_respected() {
        let rule = rule();
        for host in [
            "example.com",
            "work.example.com",
            "deep.work.example.com",
            "EXAMPLE.COM.",
        ] {
            assert!(rule.matches(&request(host, None)), "{host}");
        }
        for host in ["evil-example.com", "example.com.evil.org", "notexample.com"] {
            assert!(!rule.matches(&request(host, None)), "{host}");
        }
        let mut exact = rule;
        exact.include_subdomains = false;
        assert!(!exact.matches(&request("work.example.com", None)));
    }

    #[test]
    fn all_conditions_must_match_and_unknown_source_is_skipped() {
        let mut rule = rule();
        rule.source_app = Some("com.tinyspeck.slackmacgap".into());
        rule.url_pattern = Some(UrlPattern::compile("https://*/project/*").unwrap());
        assert!(rule.matches(&request("work.example.com", Some("slack"))));
        assert!(!rule.matches(&request("work.example.com", None)));
        assert!(!rule.matches(&request("work.example.com", Some("mail"))));
        assert!(!rule.matches(&request("other.com", Some("slack"))));
    }

    #[test]
    fn glob_is_anchored_unicode_aware_and_supports_literal_query_marks() {
        for (pattern, text, expected) in [
            ("https://a/*", "https://a/one/two", true),
            ("https://a/*", "prefixhttps://a/one", false),
            ("*", "", true),
            ("a?c", "aéc", true),
            ("a?c", "ac", false),
            (r"*\?q=*", "https://a/?q=test", true),
            (r"*\?q=*", "https://a/Xq=test", false),
            ("a**b", "ab", true),
            ("a*a", "a", false),
            ("*a?", "ab", true),
            ("*a?", "a", false),
        ] {
            assert_eq!(
                UrlPattern::compile(pattern).unwrap().matches(text),
                expected,
                "{pattern} {text}"
            );
        }
        assert!(UrlPattern::compile("trailing\\").is_err());
        assert!(UrlPattern::compile("").is_err());
    }

    #[test]
    fn first_match_wins_and_missing_source_can_reach_later_rules() {
        let mut router = Router::emergency();
        router.targets.insert(
            "work".into(),
            Target {
                bundle_id: "com.google.Chrome".into(),
                profile: Some("Profile 1".into()),
                incognito: false,
            },
        );
        let mut first = rule();
        first.source_app = Some("com.tinyspeck.slackmacgap".into());
        let mut second = rule();
        second.name = "General".into();
        second.target = "safari".into();
        router.rules = vec![first, second];
        assert_eq!(
            router
                .route(&request("example.com", Some("slack")))
                .rule_name,
            Some("Work")
        );
        assert_eq!(
            router.route(&request("example.com", None)).rule_name,
            Some("General")
        );
        assert_eq!(router.route(&request("other.com", None)).rule_name, None);
    }
}
