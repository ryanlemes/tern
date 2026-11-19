use crate::{SAFARI_ID, routing::Target};

#[derive(Debug, PartialEq, Eq)]
pub enum LaunchPlan {
    OpenUrl,
    ChromeArguments(Vec<String>),
}

/// Keep URLs as a single process argument. Never interpolate a shell command.
pub fn launch_plan(target: &Target, original_url: &str) -> LaunchPlan {
    if !target.requires_context() {
        return LaunchPlan::OpenUrl;
    }
    let mut args = Vec::new();
    if let Some(profile) = &target.profile {
        args.push(format!("--profile-directory={profile}"));
    }
    if target.incognito {
        args.push("--incognito".into());
    }
    args.push(original_url.to_owned());
    LaunchPlan::ChromeArguments(args)
}

/// Never silently drop a requested profile or private context.
pub fn may_retry_in_safari(target: &Target) -> bool {
    !target.requires_context() && !target.bundle_id.eq_ignore_ascii_case(SAFARI_ID)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_arguments_preserve_profile_and_url_without_a_shell() {
        let target = Target {
            bundle_id: "com.google.Chrome".into(),
            profile: Some("Profile 1".into()),
            incognito: true,
        };
        let url = "https://example.com/?q=$(touch%20/tmp/no)&x='quoted'#fragment";
        assert_eq!(
            launch_plan(&target, url),
            LaunchPlan::ChromeArguments(vec![
                "--profile-directory=Profile 1".into(),
                "--incognito".into(),
                url.into()
            ])
        );
        assert!(!may_retry_in_safari(&target));
    }

    #[test]
    fn only_ordinary_non_safari_targets_get_one_fallback() {
        let mut target = Target {
            bundle_id: "org.mozilla.firefox".into(),
            profile: None,
            incognito: false,
        };
        assert!(may_retry_in_safari(&target));
        assert_eq!(launch_plan(&target, "https://a.com"), LaunchPlan::OpenUrl);
        target.incognito = true;
        assert!(!may_retry_in_safari(&target));
        target.incognito = false;
        target.profile = Some("Default".into());
        assert!(!may_retry_in_safari(&target));
        assert!(!may_retry_in_safari(&Target::safari()));
        target = Target::safari();
        target.bundle_id.make_ascii_lowercase();
        assert!(!may_retry_in_safari(&target));
    }
}
