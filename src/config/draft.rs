//! A visual edit keeps the raw values and the original TOML document. Compiled
//! routing rules cannot serve as an edit model because normalization loses input.
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, TableLike, Value};

use super::{Config, RuleConfig, TargetConfig, ValidationField, compile, parse};
use crate::routing::Router;

const FIRST_RUN: &str =
    "fallback = \"safari\"\n\n[targets.safari]\nbundle_id = \"com.apple.Safari\"\n";

#[derive(Clone)]
pub struct ConfigDraft {
    snapshot: Snapshot,
    original: Config,
    config: Config,
    rule_origins: Vec<Option<usize>>,
    target_origins: BTreeMap<String, String>,
}

#[derive(Clone, PartialEq, Eq)]
struct Snapshot {
    requested_path: PathBuf,
    destination: PathBuf,
    text: Option<String>,
}

impl Snapshot {
    fn read(path: &Path) -> Result<Self> {
        let requested_path = std::path::absolute(path)?;
        let (destination, text) = match fs::canonicalize(&requested_path) {
            Ok(destination) => {
                let text = fs::read_to_string(&destination)
                    .with_context(|| format!("Cannot read {}", path.display()))?;
                (destination, Some(text))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // A dangling symlink is an existing user file. Never replace it.
                match fs::symlink_metadata(&requested_path) {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    _ => return Err(error).context("Cannot resolve the configuration path"),
                }
                (requested_path.clone(), None)
            }
            Err(error) => return Err(error).context("Cannot resolve the configuration path"),
        };
        Ok(Self {
            requested_path,
            destination,
            text,
        })
    }

    fn check_current(&self) -> Result<()> {
        ensure!(
            Self::read(&self.requested_path)? == *self,
            "Configuration changed on disk. Reload from Disk before saving."
        );
        Ok(())
    }
}

impl ConfigDraft {
    pub fn read(path: &Path) -> Result<Self> {
        Self::from_snapshot(Snapshot::read(path)?)
    }

    fn from_snapshot(snapshot: Snapshot) -> Result<Self> {
        let text = snapshot.text.as_deref().unwrap_or(FIRST_RUN);
        let original: Config = toml::from_str(text).context("Invalid TOML configuration")?;
        compile(original.clone())?;
        let rule_origins = (0..original.rules.len()).map(Some).collect();
        let target_origins = original
            .targets
            .keys()
            .map(|name| (name.clone(), name.clone()))
            .collect();
        Ok(Self {
            snapshot,
            config: original.clone(),
            original,
            rule_origins,
            target_origins,
        })
    }

    pub fn is_new(&self) -> bool {
        self.snapshot.text.is_none()
    }

    pub fn is_dirty(&self) -> bool {
        self.config != self.original
            || self
                .rule_origins
                .iter()
                .copied()
                .ne((0..self.original.rules.len()).map(Some))
            || self
                .target_origins
                .iter()
                .any(|(name, original)| name != original)
    }

    pub fn rules(&self) -> &[RuleConfig] {
        &self.config.rules
    }

    pub fn targets(&self) -> &BTreeMap<String, TargetConfig> {
        &self.config.targets
    }

    pub fn fallback(&self) -> &str {
        &self.config.fallback
    }

    pub fn set_fallback(&mut self, name: String) {
        self.config.fallback = name;
    }

    pub fn add_rule(&mut self, rule: RuleConfig) {
        self.config.rules.push(rule);
        self.rule_origins.push(None);
    }

    pub fn replace_rule(&mut self, index: usize, rule: RuleConfig) {
        self.config.rules[index] = rule;
    }

    pub fn remove_rule(&mut self, index: usize) {
        self.config.rules.remove(index);
        self.rule_origins.remove(index);
    }

    pub fn swap_rules(&mut self, first: usize, second: usize) {
        self.config.rules.swap(first, second);
        self.rule_origins.swap(first, second);
    }

    pub fn set_target(
        &mut self,
        old_name: Option<&str>,
        name: String,
        target: TargetConfig,
    ) -> Result<()> {
        ValidationField::Name.require(
            old_name == Some(name.as_str()) || !self.config.targets.contains_key(&name),
            || format!("A browser target named {name} already exists"),
        )?;
        if let Some(old) = old_name
            && old != name
        {
            self.config.targets.remove(old);
            if let Some(origin) = self.target_origins.remove(old) {
                self.target_origins.insert(name.clone(), origin);
            }
            if self.config.fallback == old {
                self.config.fallback.clone_from(&name);
            }
            for rule in &mut self.config.rules {
                if rule.target == old {
                    rule.target.clone_from(&name);
                }
            }
        }
        self.config.targets.insert(name, target);
        Ok(())
    }

    pub fn remove_target(&mut self, name: &str) -> Result<()> {
        let mut references = Vec::new();
        if self.config.fallback == name {
            references.push("the fallback".to_owned());
        }
        references.extend(
            self.rules()
                .iter()
                .enumerate()
                .filter(|(_, rule)| rule.target == name)
                .map(|(index, rule)| {
                    rule.name
                        .clone()
                        .unwrap_or_else(|| format!("Rule {}", index + 1))
                }),
        );
        ensure!(
            references.is_empty(),
            "{name} is used by {}. Change those destinations before deleting it.",
            references.join(", ")
        );
        self.config.targets.remove(name);
        self.target_origins.remove(name);
        Ok(())
    }

    pub fn router(&self) -> Result<Router> {
        compile(self.config.clone())
    }

    fn render(&self) -> Result<String> {
        let text = self.snapshot.text.as_deref().unwrap_or(FIRST_RUN);
        if !self.is_dirty() {
            return Ok(text.to_owned());
        }
        let mut doc: DocumentMut = text.parse()?;
        set_string(doc.as_table_mut(), "fallback", Some(&self.config.fallback));
        self.render_targets(
            doc["targets"]
                .as_table_like_mut()
                .context("Expected browser targets")?,
        )?;
        self.render_rules(&mut doc)?;
        let rendered = doc.to_string();
        let round_trip: Config = toml::from_str(&rendered)?;
        ensure!(
            round_trip == self.config,
            "Could not preserve all configuration settings"
        );
        Ok(rendered)
    }

    fn render_targets(&self, targets: &mut dyn TableLike) -> Result<()> {
        let originals: BTreeMap<_, _> = targets
            .iter()
            .map(|(name, item)| (name.to_owned(), item.clone()))
            .collect();
        for name in originals.keys() {
            if self.target_origins.get(name) != Some(name) {
                targets.remove(name);
            }
        }
        for (name, raw) in self.targets() {
            if targets.get(name).is_none() {
                let original = self
                    .target_origins
                    .get(name)
                    .and_then(|key| originals.get(key));
                targets.insert(
                    name,
                    original
                        .cloned()
                        .unwrap_or_else(|| Item::Table(Table::new())),
                );
            }
            let target = targets
                .get_mut(name)
                .and_then(Item::as_table_like_mut)
                .context("Expected a browser target table")?;
            set_string(target, "bundle_id", Some(&raw.bundle_id));
            set_string(target, "profile", raw.profile.as_deref());
            set_bool(target, "incognito", raw.incognito);
        }
        Ok(())
    }

    fn render_rules(&self, doc: &mut DocumentMut) -> Result<()> {
        let originals = doc.get("rules");
        if let Some(array) = originals.and_then(Item::as_array) {
            let mut changed = array.clone();
            changed.clear();
            for (rule, origin) in self.rules().iter().zip(&self.rule_origins) {
                let original = origin.and_then(|index| array.get(index));
                let mut value = original
                    .cloned()
                    .unwrap_or_else(|| Value::InlineTable(Default::default()));
                write_rule(
                    value
                        .as_inline_table_mut()
                        .context("Expected an inline rule table")?,
                    rule,
                );
                if original.is_some() {
                    changed.push_formatted(value);
                } else {
                    changed.push(value);
                }
            }
            doc["rules"] = Item::Value(Value::Array(changed));
        } else if originals.is_some() || !self.rules().is_empty() {
            let originals = originals.and_then(Item::as_array_of_tables);
            let positions: Vec<_> = originals
                .into_iter()
                .flatten()
                .filter_map(Table::position)
                .collect();
            let mut changed = ArrayOfTables::new();
            for (index, (rule, origin)) in self.rules().iter().zip(&self.rule_origins).enumerate() {
                let mut table = origin
                    .and_then(|index| originals.and_then(|rules| rules.get(index)))
                    .cloned()
                    .unwrap_or_default();
                if let Some(position) = positions.get(index).or_else(|| positions.last()) {
                    table.set_position(*position);
                }
                write_rule(&mut table, rule);
                changed.push(table);
            }
            doc["rules"] = Item::ArrayOfTables(changed);
        }
        Ok(())
    }

    pub(super) fn save(&mut self, path: &Path) -> Result<(Router, fs::Metadata)> {
        ensure!(
            std::path::absolute(path)? == self.snapshot.requested_path,
            "Configuration path changed"
        );
        let text = self.render()?;
        let router = parse(&text)?;
        self.snapshot.check_current()?;
        let destination = &self.snapshot.destination;
        let directory = destination
            .parent()
            .context("Configuration has no parent directory")?;
        fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        if self.snapshot.text.is_some() {
            file.as_file()
                .set_permissions(fs::metadata(destination)?.permissions())?;
        }
        file.write_all(text.as_bytes())?;
        file.as_file().sync_all()?;
        let metadata = file.as_file().metadata()?;
        self.snapshot.check_current()?;
        if self.snapshot.text.is_some() {
            file.persist(destination)
                .context("Cannot replace the configuration file")?;
        } else {
            file.persist_noclobber(destination)
                .context("Cannot create the configuration file")?;
        }
        let destination = fs::canonicalize(destination).unwrap_or_else(|_| destination.clone());
        self.snapshot.destination = destination;
        self.snapshot.text = Some(text);
        self.original = self.config.clone();
        self.rule_origins = (0..self.rules().len()).map(Some).collect();
        self.target_origins = self
            .targets()
            .keys()
            .map(|name| (name.clone(), name.clone()))
            .collect();
        Ok((router, metadata))
    }
}

fn replace_value(table: &mut dyn TableLike, key: &str, mut value: Value) {
    if let Some(old) = table.get_mut(key).and_then(Item::as_value_mut) {
        *value.decor_mut() = old.decor().clone();
        *old = value;
    } else {
        table.insert(key, Item::Value(value));
    }
}

fn set_string(table: &mut dyn TableLike, key: &str, text: Option<&str>) {
    if table.get(key).and_then(Item::as_str) == text {
        return;
    }
    if let Some(text) = text {
        replace_value(table, key, Value::from(text));
    } else {
        table.remove(key);
    }
}

fn set_bool(table: &mut dyn TableLike, key: &str, value: bool) {
    if table.get(key).and_then(Item::as_bool).unwrap_or(false) != value {
        replace_value(table, key, Value::from(value));
    }
}

fn write_rule(table: &mut dyn TableLike, rule: &RuleConfig) {
    set_string(table, "name", rule.name.as_deref());
    set_string(table, "target", Some(&rule.target));
    set_string(table, "host", rule.host.as_deref());
    set_bool(table, "include_subdomains", rule.include_subdomains);
    set_string(table, "url_pattern", rule.url_pattern.as_deref());
    set_string(table, "source_app", rule.source_app.as_deref());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::{ConfigStore, EXAMPLE},
        routing::Request,
    };

    #[test]
    fn reorders_rules_with_comments_and_renames_references() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let text = EXAMPLE
            .replacen("[[rules]]", "# GitHub comment\n[[rules]]", 1)
            .replacen(
                "name = \"Private example\"",
                "# Private comment\nname = \"Private example\"",
                1,
            );
        fs::write(&path, text).unwrap();
        let mut store = ConfigStore::new(path.clone());
        let mut draft = ConfigDraft::read(&path).unwrap();
        draft.swap_rules(0, 1);
        let safari = draft.targets()["safari"].clone();
        draft
            .set_target(Some("safari"), "Default Safari".into(), safari)
            .unwrap();
        let work = draft.targets()["work"].clone();
        draft
            .set_target(Some("work"), "office".into(), work)
            .unwrap();
        assert!(
            draft
                .remove_target("office")
                .unwrap_err()
                .to_string()
                .contains("GitHub in work profile")
        );
        store.save_draft(&mut draft).unwrap();

        let saved = fs::read_to_string(&path).unwrap();
        let private = saved
            .find("# Private comment\nname = \"Private example\"")
            .unwrap();
        let github = saved
            .find("# GitHub comment\n[[rules]]\nname = \"GitHub in work profile\"")
            .unwrap();
        assert!(private < github);
        assert!(saved.contains("# The directory shown in chrome://version"));
        assert!(saved.contains("# Optional full-URL pattern"));
        assert!(!draft.is_dirty());
        assert_eq!(store.active().fallback(), "Default Safari");
        assert_eq!(
            store
                .active()
                .route(&Request::parse("https://github.com", None).unwrap())
                .target_name,
            "office"
        );
    }

    #[test]
    fn inline_and_dotted_document_shapes_survive_changes() {
        for targets in [
            "targets = { safari = { bundle_id = 'com.apple.Safari' } }",
            "targets.safari.bundle_id = 'com.apple.Safari'",
            "[targets.safari]\nbundle_id = 'com.apple.Safari'",
        ] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("config.toml");
            let text = format!(
                "fallback = 'safari' # retained\nrules = [\n  # associated with first rule\n  {{ host = 'first.test', target = 'safari' }},\n  {{ host = 'second.test', target = 'safari' }},\n]\n{targets}\n"
            );
            fs::write(&path, text).unwrap();
            let mut draft = ConfigDraft::read(&path).unwrap();
            draft.swap_rules(0, 1);
            draft
                .set_target(
                    None,
                    "private".into(),
                    TargetConfig {
                        bundle_id: crate::CHROME_ID.into(),
                        profile: Some("Profile 1".into()),
                        incognito: true,
                    },
                )
                .unwrap();
            let mut store = ConfigStore::new(path.clone());
            store.save_draft(&mut draft).unwrap();
            let saved = fs::read_to_string(path).unwrap();
            assert!(saved.contains("fallback = 'safari' # retained"));
            assert!(saved.contains("# associated with first rule\n  { host = 'first.test'"));
            assert!(saved.find("second.test") < saved.find("first.test"));
        }
    }

    #[test]
    fn saves_new_config_and_keeps_active_rules_when_file_changes_or_validation_fails() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("nested/config.toml");
        let mut store = ConfigStore::new(path.clone());
        let mut draft = ConfigDraft::read(&path).unwrap();
        assert!(draft.is_new());
        assert!(!path.exists());
        store.save_draft(&mut draft).unwrap();
        assert!(!draft.is_new());
        assert!(store.loaded());
        assert_eq!(store.error(), None);

        draft.set_fallback("missing".into());
        let saved = fs::read_to_string(&path).unwrap();
        assert!(store.save_draft(&mut draft).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), saved);
        assert_eq!(store.active().fallback(), "safari");

        draft.set_fallback("safari".into());
        fs::write(&path, EXAMPLE).unwrap();
        assert!(
            store
                .save_draft(&mut draft)
                .unwrap_err()
                .to_string()
                .contains("changed on disk")
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), EXAMPLE);
        assert_eq!(store.active().rule_count(), 0);
    }

    #[test]
    fn preview_uses_draft_order_sources_and_fallback_without_activating_them() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(&path, EXAMPLE).unwrap();
        let mut draft = ConfigDraft::read(&path).unwrap();
        draft.add_rule(RuleConfig {
            target: "private".into(),
            host: Some("github.com".into()),
            source_app: Some("com.example.sender".into()),
            name: None,
            include_subdomains: false,
            url_pattern: None,
        });
        draft.swap_rules(0, 3);
        let router = draft.router().unwrap();
        let route = |url, source| {
            router
                .route(&Request::parse(url, source).unwrap())
                .target_name
        };
        assert_eq!(
            route("https://github.com", Some("com.example.sender")),
            "private"
        );
        assert_eq!(route("https://github.com", None), "work");
        assert_eq!(route("https://example.net", None), "safari");
        let live = super::super::read(&path).unwrap();
        assert_eq!(
            live.route(&Request::parse("https://github.com", Some("com.example.sender")).unwrap())
                .target_name,
            "work"
        );
    }

    #[cfg(unix)]
    #[test]
    fn preserves_symlink_and_existing_permissions() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("real.toml");
        let path = directory.path().join("config.toml");
        fs::write(&target, EXAMPLE).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
        symlink(&target, &path).unwrap();
        let mut store = ConfigStore::new(path.clone());
        let mut draft = ConfigDraft::read(&path).unwrap();
        draft.set_fallback("work".into());
        store.save_draft(&mut draft).unwrap();
        assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert_eq!(
            parse(&fs::read_to_string(&target).unwrap())
                .unwrap()
                .fallback(),
            "work"
        );
    }
}
