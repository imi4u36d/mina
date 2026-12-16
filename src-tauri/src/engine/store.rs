// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::paths::{self, Paths};

use super::descriptor::{self, EngineDescriptor, ModelLayout};
use super::manifest::{Manifest, Tuning};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackView {
    pub id: String,
    pub version: String,
    pub root: String,
    pub source: String,
    pub removable: bool,
}

#[derive(Debug, Clone)]
pub struct InstalledPack {
    pub id: String,
    pub version: String,
    pub root: PathBuf,
    pub source: String,
    pub removable: bool,
    pub manifest: Manifest,
}

impl InstalledPack {
    pub fn view(&self) -> PackView {
        PackView {
            id: self.id.clone(),
            version: self.version.clone(),
            root: self.root.display().to_string(),
            source: self.source.clone(),
            removable: self.removable,
        }
    }

    pub fn descriptor(&self) -> EngineDescriptor {
        let fallback = descriptor::descriptor(&self.id);
        self.manifest.describe(&fallback)
    }
}

#[derive(Debug, Default, Clone)]
pub struct InstalledPacks {
    pub by_engine: BTreeMap<String, Vec<InstalledPack>>,
    pub issues: Vec<String>,
}

impl InstalledPacks {
    pub fn scan(paths: &Paths) -> Self {
        let mut result = Self::default();
        let mut seen: Vec<PathBuf> = Vec::new();

        if let Some(extra) = crate::paths::env_var("ENGINE_PACKS_DIR") {
            result.scan_root(Path::new(&extra), "override", true, &mut seen);
        }
        result.scan_root(&paths.engines_dir(), "user", true, &mut seen);

        // Checkout builds can point the scanner at vendor/engines explicitly;
        // the shipped app must not treat build artefacts as installed packs.
        if let Some(vendor) = crate::paths::env_var("VENDOR_DIR") {
            result.scan_root(
                Path::new(&vendor).join("engines").as_path(),
                "vendor",
                false,
                &mut seen,
            );
        }

        if let Ok(exe) = std::env::current_exe() {
            if let Some(contents) = exe.parent().and_then(Path::parent) {
                let bundled = contents.join("Resources/engines");
                result.scan_root(&bundled, "bundle", false, &mut seen);
            }
        }

        for packs in result.by_engine.values_mut() {
            packs.sort_by(|left, right| version_cmp(&right.version, &left.version));
            packs.dedup_by(|left, right| left.root == right.root);
        }
        result
    }

    fn scan_root(&mut self, root: &Path, source: &str, removable: bool, seen: &mut Vec<PathBuf>) {
        if !root.is_dir() {
            return;
        }
        if root.join("manifest.json").is_file() {
            self.add(root, source, removable, seen);
            return;
        }
        let Ok(children) = std::fs::read_dir(root) else {
            return;
        };
        for child in children.flatten() {
            let id_dir = child.path();
            if !id_dir.is_dir() {
                continue;
            }
            let Ok(versions) = std::fs::read_dir(&id_dir) else {
                continue;
            };
            for version in versions.flatten() {
                let version_dir = version.path();
                if version_dir.is_dir() {
                    self.add(&version_dir, source, removable, seen);
                }
            }
        }
    }

    fn add(&mut self, root: &Path, source: &str, removable: bool, seen: &mut Vec<PathBuf>) {
        let normalized = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        if seen.contains(&normalized) {
            return;
        }
        match Manifest::load(root) {
            Ok(manifest) => {
                let version = if manifest.version.trim().is_empty() {
                    root.file_name()
                        .map(|value| value.to_string_lossy().to_string())
                        .unwrap_or_default()
                } else {
                    manifest.version.clone()
                };
                seen.push(normalized);
                let pack = InstalledPack {
                    id: manifest.id.clone(),
                    version,
                    root: root.to_path_buf(),
                    source: source.to_string(),
                    removable,
                    manifest,
                };
                self.by_engine
                    .entry(pack.id.clone())
                    .or_default()
                    .push(pack);
            }
            Err(error) => self.issues.push(format!("{}: {error}", root.display())),
        }
    }

    pub fn latest(&self, id: &str) -> Option<&InstalledPack> {
        self.by_engine.get(id).and_then(|packs| packs.first())
    }

    pub fn all(&self) -> impl Iterator<Item = &InstalledPack> {
        self.by_engine.values().flat_map(|packs| packs.iter())
    }
}

pub fn version_cmp(left: &str, right: &str) -> std::cmp::Ordering {
    fn parts(value: &str) -> Vec<u64> {
        value
            .split(|ch: char| !ch.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .filter_map(|part| part.parse::<u64>().ok())
            .collect()
    }
    let left = parts(left);
    let right = parts(right);
    let length = left.len().max(right.len());
    for index in 0..length {
        match left
            .get(index)
            .unwrap_or(&0)
            .cmp(right.get(index).unwrap_or(&0))
        {
            std::cmp::Ordering::Equal => {}
            other => return other,
        }
    }
    left.len().cmp(&right.len())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EngineConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub version: Option<String>,
    pub port: Option<u16>,
    pub last_model: Option<String>,
    pub auto_start: bool,
    pub tuning: Option<Tuning>,
    pub draft_assignments: Option<BTreeMap<String, String>>,
    /// Per-model settings for the engines that have no settings API of their
    /// own: model id -> field -> value. oMLX keeps these in its own store and
    /// is not in this map. See `docs/model-settings.md`.
    pub model_settings: Option<BTreeMap<String, Value>>,
}

fn default_true() -> bool {
    true
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            version: None,
            port: None,
            last_model: None,
            auto_start: false,
            tuning: None,
            draft_assignments: None,
            model_settings: None,
        }
    }
}

#[derive(Debug)]
pub struct EngineConfigStore {
    path: PathBuf,
    entries: BTreeMap<String, Value>,
}

impl EngineConfigStore {
    pub fn load(paths: &Paths) -> Self {
        let path = paths.engine_config_file();
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<BTreeMap<String, Value>>(&text).ok())
            .unwrap_or_default();
        Self { path, entries }
    }

    pub fn config(&self, id: &str) -> EngineConfig {
        self.entries
            .get(id)
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default()
    }

    pub fn port(&self, id: &str, descriptor: &EngineDescriptor) -> u16 {
        self.config(id)
            .port
            .filter(|port| *port > 0)
            .unwrap_or(descriptor.default_port)
    }

    pub fn tuning(&self, id: &str) -> Tuning {
        Tuning::effective(id, self.config(id).tuning.as_ref())
    }

    pub fn set(&mut self, id: &str, config: &EngineConfig) -> Result<(), String> {
        let value = serde_json::to_value(config).map_err(|error| error.to_string())?;
        self.entries.insert(id.to_string(), value);
        self.save()
    }

    pub fn active_id(&self) -> Option<String> {
        self.entries
            .get("active")
            .and_then(|value| value.get("version"))
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    pub fn default_id(&self) -> Option<String> {
        self.entries
            .get("default")
            .and_then(|value| value.get("version"))
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    pub fn set_active(&mut self, id: &str) -> Result<(), String> {
        self.entries.insert(
            "active".into(),
            serde_json::json!({"enabled": true, "autoStart": false, "version": id}),
        );
        self.entries.insert(
            "default".into(),
            serde_json::json!({"enabled": true, "autoStart": false, "version": id}),
        );
        self.save()
    }

    pub fn set_default(&mut self, id: &str) -> Result<(), String> {
        self.entries.insert(
            "default".into(),
            serde_json::json!({"enabled": true, "autoStart": false, "version": id}),
        );
        self.save()
    }

    fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let text =
            serde_json::to_string_pretty(&self.entries).map_err(|error| error.to_string())?;
        std::fs::write(&self.path, text).map_err(|error| error.to_string())
    }
}

/// Resolve a selected model id to its on-disk directory. Nested layouts preserve
/// the repository path (`owner/repo`); flat layouts use `owner--repo`.
pub fn model_path(paths: &Paths, id: &str, layout: ModelLayout, model: &str) -> PathBuf {
    let base = paths::repository_base(model);
    if id == "splash" && layout == ModelLayout::Nested && paths::is_safe_repository(base) {
        // Splash reads MINA's model root and the pack's older data root;
        // prefer whichever actually holds the model, so the root the scanner
        // picks never hides a download from the launcher.
        for root in crate::models::splash_model_roots(paths) {
            let candidate = root.join(base);
            if candidate.exists() {
                return candidate;
            }
        }
        return paths.models_dir("splash").join(base);
    }
    let root = paths.engine_models_dir(id);
    match layout {
        ModelLayout::Nested if paths::is_safe_repository(base) => root.join(base),
        _ => root.join(paths::model_folder_name(base)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_sort_numerically() {
        assert_eq!(version_cmp("1.10.0", "1.9.9"), std::cmp::Ordering::Greater);
        assert_eq!(version_cmp("2.13.3", "2.13.10"), std::cmp::Ordering::Less);
    }
}
