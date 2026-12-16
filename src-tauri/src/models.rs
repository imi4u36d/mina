// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::engine::descriptor::{EngineDescriptor, ModelLayout};
use crate::engine::manifest::Manifest;
use crate::engine::store::InstalledPack;
use crate::paths::{self, Paths};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRow {
    pub id: String,
    pub engine: String,
    pub name: String,
    pub path: String,
    pub bytes: u64,
    pub modified: f64,
    pub quantization: Option<String>,
    pub family: Option<String>,
    pub capabilities: Vec<String>,
    /// A symlink into `shared-models`, or (for Splash) a shared copy read via
    /// `--target`. The row is still engine-specific; the weights are not.
    pub shared: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    pub id: String,
    pub engine: String,
    pub name: String,
    pub detail: String,
    pub memory_gb: u32,
    pub size_gb: u32,
    pub installed: bool,
    pub repo: String,
    pub variant: Option<String>,
    pub quant: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub chip: String,
    pub cpu_cores: usize,
    pub memory_bytes: u64,
    pub disk_free_bytes: u64,
    pub platform: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMemoryUsage {
    pub used_bytes: u64,
    pub total_bytes: u64,
}

pub fn installed_model_ids(paths: &Paths, engine: &str, layout: ModelLayout) -> Vec<String> {
    installed_models(paths, engine, layout)
        .into_iter()
        .map(|row| row.id)
        .collect()
}

pub fn installed_models(paths: &Paths, engine: &str, layout: ModelLayout) -> Vec<ModelRow> {
    let mut rows = installed_models_with_drafts(paths, engine, layout);
    // DFlash2 draft heads are auxiliary weights, not launch targets. The model
    // page offers them from a main model's draft menu instead of as a model.
    rows.retain(|row| !is_draft_model(&row.id) && !is_marked_draft(Path::new(&row.path)));
    rows
}

pub fn installed_models_with_drafts(
    paths: &Paths,
    engine: &str,
    layout: ModelLayout,
) -> Vec<ModelRow> {
    let mut rows: Vec<ModelRow> = Vec::new();
    let shared_root = paths.shared_models_dir();
    let roots = if engine == "splash" {
        splash_model_roots(paths)
    } else {
        vec![paths.engine_models_dir(engine)]
    };
    for root in &roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        match layout {
            ModelLayout::Nested => {
                for owner in entries.flatten() {
                    let owner_path = owner.path();
                    let Some(owner_name) = clean_name(&owner_path) else {
                        continue;
                    };
                    if !owner_path.is_dir() {
                        continue;
                    }
                    let Ok(repos) = std::fs::read_dir(&owner_path) else {
                        continue;
                    };
                    for repo in repos.flatten() {
                        let repo_path = repo.path();
                        if !repo_path.is_dir() {
                            continue;
                        }
                        if repo_path
                            .join(crate::downloads::INCOMPLETE_MARKER)
                            .is_file()
                        {
                            continue;
                        }
                        let Some(repo_name) = clean_name(&repo_path) else {
                            continue;
                        };
                        let id = format!("{owner_name}/{repo_name}");
                        if rows.iter().any(|row| row.id == id) {
                            continue;
                        }
                        let shared = crate::sharing::is_shared_link(&repo_path, &shared_root);
                        rows.push(row_for(&id, engine, &repo_path, shared));
                    }
                }
            }
            ModelLayout::Flat | ModelLayout::External => {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !path.is_dir() {
                        continue;
                    }
                    if path.join(crate::downloads::INCOMPLETE_MARKER).is_file() {
                        continue;
                    }
                    let Some(name) = clean_name(&path) else {
                        continue;
                    };
                    if rows.iter().any(|row| row.id == name) {
                        continue;
                    }
                    let shared = crate::sharing::is_shared_link(&path, &shared_root);
                    rows.push(row_for(&name, engine, &path, shared));
                }
            }
        }
    }
    if engine == "splash" {
        // Splash keeps prepared assemblies in hidden `.resolved/<hash>` (and a
        // selected copy under `.selections/<hash>`). Their `model.json` carries
        // the hub id the launcher takes, so the app must surface them instead of
        // treating the folder as empty.
        for root in roots {
            for folder in [".resolved", ".selections"] {
                let root = root.join(folder);
                let Ok(entries) = std::fs::read_dir(&root) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !path.is_dir() {
                        continue;
                    }
                    let Ok(text) = std::fs::read_to_string(path.join("model.json")) else {
                        continue;
                    };
                    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
                        continue;
                    };
                    let Some(id) = value.get("model").and_then(serde_json::Value::as_str) else {
                        continue;
                    };
                    // A local profile's preparation records the target path,
                    // not a Hub id: the folder or shared link it serves is
                    // already a row of its own.
                    if Path::new(id).is_absolute() || id.ends_with(".gguf") {
                        continue;
                    }
                    if rows.iter().any(|row| row.id == id) {
                        continue;
                    }
                    let bytes = value
                        .get("files")
                        .and_then(serde_json::Value::as_object)
                        .map(|files| {
                            files
                                .values()
                                .filter_map(|file| {
                                    file.get("bytes").and_then(serde_json::Value::as_u64)
                                })
                                .sum()
                        })
                        .unwrap_or_else(|| directory_size(&path));
                    let modified = std::fs::metadata(&path)
                        .and_then(|metadata| metadata.modified())
                        .ok()
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|duration| duration.as_secs_f64())
                        .unwrap_or_default();
                    let base = id.rsplit('/').next().unwrap_or(id);
                    rows.push(ModelRow {
                        id: id.to_string(),
                        engine: engine.to_string(),
                        name: base.to_string(),
                        path: path.display().to_string(),
                        bytes,
                        modified,
                        quantization: quant_token(base),
                        family: Some(
                            value
                                .get("family")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_string)
                                .or_else(|| family_name(base))
                                .unwrap_or_else(|| "Splash".to_string()),
                        ),
                        capabilities: model_capabilities(&path, base),
                        shared: false,
                    });
                }
            }
        }
    }
    if engine == "splash" {
        // Splash never gets a link row: shared weights are read in place with
        // `--target`, so surface them as rows of their own.
        for row in crate::sharing::rows_for(paths, engine) {
            if !rows.iter().any(|existing| existing.id == row.id) {
                rows.push(row);
            }
        }
    }
    rows.sort_by(|left, right| {
        right
            .modified
            .partial_cmp(&left.modified)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    rows
}

fn clean_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy().to_string();
    if name.is_empty()
        || name.starts_with('.')
        || name.starts_with('_')
        || name == "models"
        || name == "shared"
    {
        None
    } else {
        Some(name)
    }
}

fn row_for(id: &str, engine: &str, path: &Path, shared: bool) -> ModelRow {
    let bytes = directory_size(path);
    let modified = std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs_f64())
        .unwrap_or_default();
    let base = id.rsplit('/').next().unwrap_or(id);
    let quantization = quant_token(base);
    ModelRow {
        id: id.to_string(),
        engine: engine.to_string(),
        name: base.replace("--", "/"),
        path: path.display().to_string(),
        bytes,
        modified,
        quantization,
        family: family_name(base),
        capabilities: model_capabilities(path, base),
        shared,
    }
}

/// What a weights directory can do, inferred without the engine running. The
/// names mirror the capability tokens the engine reports when it is up.
pub fn model_capabilities(path: &Path, name: &str) -> Vec<String> {
    let lower_name = name.to_ascii_lowercase();
    let directory = if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    let index = std::fs::read_to_string(directory.join("model_index.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let config = std::fs::read_to_string(directory.join("config.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    // Speech checkpoints are neither chat nor image models. Qwen3-TTS carries
    // `tts_model_type`, Kokoro/Ming use their own `model_type`; the directory
    // name fallback keeps older conversions discoverable too.
    if let Some(config) = config.as_ref() {
        let kind = config
            .get("model_type")
            .or_else(|| config.get("architecture"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if kind.contains("tts") || kind.contains("kokoro") {
            return vec!["speech".into()];
        }
        if config
            .get("tts_model_type")
            .and_then(serde_json::Value::as_str)
            .is_some()
        {
            return vec!["speech".into()];
        }
    }
    if let Some(index) = index.as_ref() {
        let class = index
            .get("_class_name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if class.contains("tts") || class.contains("kokoro") {
            return vec!["speech".into()];
        }
    }
    if ["qwen3-tts", "kokoro", "ming-3.0-tts", "-tts-"]
        .iter()
        .any(|token| lower_name.contains(token))
    {
        return vec!["speech".into()];
    }
    if directory.join("video_vae.safetensors").exists() {
        return vec!["video".into()];
    }
    if let Some(index) = index.as_ref() {
        let class = index
            .get("_class_name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if class.contains("video") {
            return vec!["video".into()];
        }
        if class.contains("image")
            || (index.get("transformer").is_some() && index.get("vae").is_some())
        {
            return vec!["image".into()];
        }
    }
    if let Some(config) = config.as_ref() {
        let kind = config
            .get("model_type")
            .or_else(|| config.get("architecture"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if kind.contains("video")
            || ["wan", "ltx", "hunyuan"]
                .iter()
                .any(|token| kind.contains(token))
        {
            return vec!["video".into()];
        }
        if kind.contains("image") || kind.contains("diffusion") || kind.contains("flux") {
            return vec!["image".into()];
        }
        if config.get("vision_config").is_some() {
            return vec!["chat".into(), "vision".into()];
        }
        if kind.contains("vl") || kind.contains("vision") {
            return vec!["chat".into(), "vision".into()];
        }
    }
    if ["image", "flux", "diffusion", "qwen-image", "sd3", "sdxl"]
        .iter()
        .any(|token| lower_name.contains(token))
    {
        return vec!["image".into()];
    }
    if [
        "video",
        "wan2",
        "wan-2",
        "ltx",
        "hunyuanvideo",
        "fl2va",
        "t2v",
        "i2v",
    ]
    .iter()
    .any(|token| lower_name.contains(token))
    {
        return vec!["video".into()];
    }
    let has_mmproj = std::fs::read_dir(directory)
        .map(|entries| {
            entries.flatten().any(|entry| {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                name.contains("mmproj") && name.ends_with(".gguf")
            })
        })
        .unwrap_or(false)
        || directory.join("vision").exists();
    if has_mmproj {
        return vec!["chat".into(), "vision".into()];
    }
    vec!["chat".into()]
}

pub fn quant_token(name: &str) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    let known = [
        "UD-Q4_K_M",
        "UD-Q4_K_XL",
        "UD-Q2_K_XL",
        "UD-IQ3_XXS",
        "Q4_K_M",
        "Q4_K_S",
        "Q5_K_M",
        "Q6_K",
        "Q8_0",
        "IQ3_XXS",
        "IQ3_S",
        "IQ2_XXS",
        "IQ2_XS",
        "IQ2_S",
        "IQ1_M",
        "IQ1_S",
        "Q2_K_XL",
        "Q2_K",
        "IQ4_XS",
        "Q2_0",
        "BF16",
        "FP16",
        "8BIT",
        "6BIT",
        "4BIT",
        "3BIT",
        "2BIT",
    ];
    for token in known {
        if upper.contains(token) {
            return Some(token.replace("BIT", "-bit"));
        }
    }
    let lower = name.to_ascii_lowercase();
    for token in ["8-bit", "6-bit", "4-bit", "3-bit", "2-bit", "4bit", "8bit"] {
        if lower.contains(token) {
            return Some(
                token
                    .trim_end_matches("bit")
                    .trim_end_matches('-')
                    .to_string()
                    + "-bit",
            );
        }
    }
    None
}

pub fn family_name(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let families = [
        "qwen3.8", "qwen3.6", "qwen3.5", "qwen3", "qwen", "inkling", "flint", "mimo", "llama",
        "gemma", "mistral", "deepseek", "glm",
    ];
    for family in families {
        if lower.contains(family) {
            return Some(family.to_string());
        }
    }
    None
}

/// DFlash2 draft heads are named after the repository (`…-DFlash2`) and must
/// never be offered as a main model.
pub fn is_draft_model(id: &str) -> bool {
    let base = id.rsplit('/').next().unwrap_or(id);
    base.to_ascii_lowercase().contains("dflash")
}

/// A repository installed through the model square's draft entry, which does
/// not have to carry `DFlash2` in its name.
fn is_marked_draft(path: &Path) -> bool {
    path.join(crate::downloads::DRAFT_MARKER).is_file()
}

fn has_weight_file(path: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(path) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        [".safetensors", ".bin", ".gguf", ".npz"]
            .iter()
            .any(|extension| name.ends_with(extension))
    })
}

/// A draft is a directory with a tokenizer/config plus its own weights. The
/// folder itself or its conventional `draft`/`dflash2` child both count.
pub fn is_draft_directory(path: &Path) -> bool {
    path.is_dir() && path.join("config.json").is_file() && has_weight_file(path)
}

pub fn draft_child(path: &Path) -> Option<PathBuf> {
    for name in ["draft", "dflash2"] {
        let candidate = path.join(name);
        if is_draft_directory(&candidate) {
            return Some(candidate);
        }
    }
    None
}

pub fn draft_directory(path: &Path) -> Option<PathBuf> {
    if is_draft_directory(path) {
        return Some(path.to_path_buf());
    }
    draft_child(path)
}

/// The family prefix a DFlash2 head's repository name carries: the name up to
/// its `DFlash` marker (`Qwen4-35B-A3B-Dflash2` -> `Qwen4-35B-A3B`). A head
/// named without one (a bare `DFlash2-Draft`) belongs to no family.
fn draft_family(name: &str) -> Option<&str> {
    let index = name.to_ascii_lowercase().find("dflash")?;
    let prefix = name[..index].trim_end_matches(['-', '_', '.', ' ', '/']);
    (!prefix.is_empty()).then_some(prefix)
}

/// Heads whose repository is named after another model than the family it
/// serves, as the Splash pack's `install/families.py` lists them: the
/// `Qwen3.5-122B-A10B` family's head is `incoai/Ornith-1.5-122B-DFlash2`, a
/// fine-tune of it.
const DRAFT_FAMILY_ALIASES: &[(&str, &str)] = &[("ornith-1.5-122b", "qwen3.5-122b-a10b")];

/// The family name followed by nothing or a separator, so `Qwen4-35B-A3B`
/// matches `Qwen4-35B-A3B-GSQ-RCO-IQ3_S` but not `Qwen4-35B-A3BX`.
fn starts_with_family(target: &str, family: &str) -> bool {
    target
        .strip_prefix(family)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '_', '.', ' ']))
}

/// Whether `target` (already lowercase) is a model of the family named by a
/// draft repository, directly or through one of the pack's aliases.
fn family_matches(target: &str, family: &str) -> bool {
    let family = family.to_ascii_lowercase();
    starts_with_family(target, &family)
        || DRAFT_FAMILY_ALIASES.iter().any(|(head, target_family)| {
            *head == family && starts_with_family(target, target_family)
        })
}

/// Standalone DFlash2 drafts installed as repositories of their own under an
/// engine's model roots, as their ids and directories. The model list hides
/// them (`is_draft_model`), but Splash serves one when `--draft` names it.
fn installed_drafts(paths: &Paths, engine: &str, layout: ModelLayout) -> Vec<(String, PathBuf)> {
    let roots = if engine == "splash" {
        splash_model_roots(paths)
    } else {
        vec![paths.engine_models_dir(engine)]
    };
    let mut drafts = Vec::new();
    for root in &roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        match layout {
            ModelLayout::Nested => {
                for owner in entries.flatten() {
                    let owner_path = owner.path();
                    if !owner_path.is_dir() {
                        continue;
                    }
                    let Some(owner_name) = clean_name(&owner_path) else {
                        continue;
                    };
                    let Ok(repos) = std::fs::read_dir(&owner_path) else {
                        continue;
                    };
                    for repo in repos.flatten() {
                        let repo_path = repo.path();
                        if !repo_path.is_dir() {
                            continue;
                        }
                        let Some(repo_name) = clean_name(&repo_path) else {
                            continue;
                        };
                        let id = format!("{owner_name}/{repo_name}");
                        if repo_path
                            .join(crate::downloads::INCOMPLETE_MARKER)
                            .is_file()
                            || (!is_draft_model(&id) && !is_marked_draft(&repo_path))
                        {
                            continue;
                        }
                        if let Some(directory) = draft_directory(&repo_path) {
                            drafts.push((id, directory));
                        }
                    }
                }
            }
            ModelLayout::Flat | ModelLayout::External => {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !path.is_dir() {
                        continue;
                    }
                    let Some(name) = clean_name(&path) else {
                        continue;
                    };
                    if path.join(crate::downloads::INCOMPLETE_MARKER).is_file()
                        || (!is_draft_model(&name) && !is_marked_draft(&path))
                    {
                        continue;
                    }
                    if let Some(directory) = draft_directory(&path) {
                        drafts.push((name, directory));
                    }
                }
            }
        }
    }
    drafts
}

/// The installed DFlash2 head released for `model`'s family. A head downloaded
/// on its own lives beside the target as another repository
/// (`RadixArk/Qwen4-35B-A3B-Dflash2`), not inside its folder, so Auto must find
/// it by family name to pass `--draft`; without one Splash refuses to prepare
/// local files, as it may not reach the Hub for the family's released head.
fn matching_installed_draft(
    paths: &Paths,
    engine: &str,
    layout: ModelLayout,
    model: &str,
) -> Option<PathBuf> {
    if engine != "splash" {
        return None;
    }
    let base = model.rsplit('/').next().unwrap_or(model);
    let base = base.split(':').next().unwrap_or(base);
    let target = base.to_ascii_lowercase();
    let mut matches: Vec<(String, PathBuf)> = installed_drafts(paths, engine, layout)
        .into_iter()
        .filter(|(id, _)| {
            let name = id.rsplit('/').next().unwrap_or(id);
            draft_family(name).is_some_and(|family| family_matches(&target, family))
        })
        .collect();
    // Several quants of one head can be installed: the shortest repository
    // name is the family's release rather than a conversion of it.
    matches.sort_by(|left, right| {
        left.0
            .len()
            .cmp(&right.0.len())
            .then_with(|| left.0.cmp(&right.0))
    });
    matches.into_iter().next().map(|(_, directory)| directory)
}

fn draft_path_allowed(paths: &Paths, path: &Path) -> bool {
    [
        paths.models_root(),
        paths.splash_models_dir(),
        paths.shared_models_dir(),
    ]
    .iter()
    .any(|root| paths::contains(path, root))
}

/// Keys that may hold the assignment for one model: the exact id, the
/// repository, and both flat/nested spellings. This keeps a binding alive when
/// the same weights are addressed through a symlink.
pub fn draft_keys(model: &str) -> Vec<String> {
    let base = paths::repository_base(model).to_string();
    let flat = paths::model_folder_name(&base);
    let mut keys = vec![model.to_string(), base.clone(), flat.clone()];
    if flat.contains("--") {
        keys.push(flat.replace("--", "/"));
    }
    let mut seen = BTreeSet::new();
    keys.retain(|key| seen.insert(key.clone()));
    keys
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftChoice {
    /// Follow the engine-level draft setting and the model's own draft.
    Auto,
    /// Launch without `--draft`, even if the model or engine has one.
    Off,
    /// A specific draft directory.
    Custom(String),
}

pub fn draft_choice(assignments: Option<&BTreeMap<String, String>>, model: &str) -> DraftChoice {
    let Some(assignments) = assignments else {
        return DraftChoice::Auto;
    };
    for key in draft_keys(model) {
        if let Some(value) = assignments.get(&key) {
            if value.trim().is_empty() {
                return DraftChoice::Off;
            }
            return DraftChoice::Custom(value.clone());
        }
    }
    DraftChoice::Auto
}

pub fn apply_draft_choice(
    assignments: &mut Option<BTreeMap<String, String>>,
    model: &str,
    choice: &DraftChoice,
) {
    let mut map = assignments.take().unwrap_or_default();
    for key in draft_keys(model) {
        map.remove(&key);
    }
    match choice {
        DraftChoice::Auto => {}
        DraftChoice::Off => {
            map.insert(model.to_string(), String::new());
        }
        DraftChoice::Custom(value) => {
            map.insert(model.to_string(), value.clone());
        }
    }
    *assignments = if map.is_empty() { None } else { Some(map) };
}

fn resolve_draft_value(
    paths: &Paths,
    engine: &str,
    layout: ModelLayout,
    value: &str,
    fenced: bool,
) -> Option<PathBuf> {
    let raw = PathBuf::from(value.trim());
    if raw.as_os_str().is_empty() {
        return None;
    }
    let mut candidates = Vec::new();
    if raw.is_absolute() {
        candidates.push(raw);
    } else {
        candidates.push(paths.support.join(&raw));
        candidates.push(paths.models_root().join(&raw));
        candidates.push(paths.shared_models_dir().join(&raw));
    }
    for candidate in candidates {
        if let Some(directory) = draft_directory(&candidate) {
            if !fenced || draft_path_allowed(paths, &directory) {
                return Some(directory);
            }
        }
    }
    if let Some(model) = crate::sharing::shared_model(paths, value) {
        if let Some(directory) = draft_directory(&model.path) {
            if !fenced || draft_path_allowed(paths, &directory) {
                return Some(directory);
            }
        }
    }
    let model_path = crate::engine::store::model_path(paths, engine, layout, value);
    if let Some(directory) = draft_directory(&model_path) {
        if !fenced || draft_path_allowed(paths, &directory) {
            return Some(directory);
        }
    }
    None
}

/// Precedence: an explicit per-model choice wins; Auto uses the engine-level
/// draft first and then the model's own draft. A missing custom directory falls
/// back to Auto so a deleted draft head cannot stop the engine from starting.
pub fn resolve_draft_choice(
    paths: &Paths,
    engine: &str,
    layout: ModelLayout,
    choice: &DraftChoice,
    engine_draft: Option<&str>,
    automatic: Option<PathBuf>,
) -> (Option<PathBuf>, Option<String>) {
    match choice {
        DraftChoice::Off => (None, None),
        DraftChoice::Auto => {
            if let Some(value) = engine_draft
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                match resolve_draft_value(paths, engine, layout, value, false) {
                    Some(path) => (Some(path), None),
                    None => (
                        automatic,
                        Some(format!("引擎设置的草稿头不可用，已回退模型自带：{value}")),
                    ),
                }
            } else {
                (automatic, None)
            }
        }
        DraftChoice::Custom(value) => match resolve_draft_value(paths, engine, layout, value, true)
        {
            Some(path) => (Some(path), None),
            None => (
                automatic,
                Some(format!("绑定的草稿头已找不到，已回退自动：{value}")),
            ),
        },
    }
}

/// Files Splash's local profile needs: the target GGUF (or directory), the
/// vision projector, and the model's own draft.
#[derive(Debug, Clone)]
pub struct SplashLaunchFiles {
    pub target: PathBuf,
    pub mmproj: Option<PathBuf>,
    pub draft: Option<PathBuf>,
}

pub fn splash_launch_files(path: &Path) -> Option<SplashLaunchFiles> {
    if !path.exists() {
        return None;
    }
    let root = if path.is_file() {
        path.parent().unwrap_or(path).to_path_buf()
    } else {
        path.to_path_buf()
    };
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&root)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    entries.sort();
    let mut target = path.is_file().then(|| path.to_path_buf());
    let mut mmproj = None;
    for entry in entries {
        let name = entry
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !name.ends_with(".gguf") {
            continue;
        }
        if name.contains("mmproj") || name.contains("projector") {
            mmproj.get_or_insert(entry);
        } else if target.is_none() {
            target = Some(entry);
        }
    }
    Some(SplashLaunchFiles {
        target: target.unwrap_or(root.clone()),
        mmproj,
        draft: draft_child(&root),
    })
}

/// Arguments Splash's local profile adds on top of the pack template. Keeping
/// this pure makes the `--draft` precedence testable without starting a process.
#[allow(clippy::too_many_arguments)]
pub fn splash_launch_arguments(
    paths: &Paths,
    engine: &str,
    layout: ModelLayout,
    model: &str,
    files: &SplashLaunchFiles,
    choice: &DraftChoice,
    engine_draft: Option<&str>,
    dflash_enabled: bool,
    language_only: bool,
) -> (Vec<String>, Option<String>) {
    let mut args = vec!["--target".to_string(), files.target.display().to_string()];
    if !language_only {
        if let Some(mmproj) = files.mmproj.as_ref() {
            args.extend(["--mmproj".into(), mmproj.display().to_string()]);
        }
    }
    let (draft, warning) = if dflash_enabled {
        // A head installed beside the target is found by family, so Auto
        // works for a model whose folder carries no `draft` child.
        let automatic = files
            .draft
            .clone()
            .or_else(|| matching_installed_draft(paths, engine, layout, model));
        resolve_draft_choice(paths, engine, layout, choice, engine_draft, automatic)
    } else {
        (None, None)
    };
    if let Some(draft) = draft {
        args.extend(["--draft".into(), draft.display().to_string()]);
    }
    (args, warning)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftOptionView {
    pub id: String,
    pub label: String,
    pub path: String,
    pub kind: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftOptionsView {
    pub model: String,
    pub editable: bool,
    pub note: Option<String>,
    pub automatic: Option<DraftOptionView>,
    pub options: Vec<DraftOptionView>,
    pub current: String,
    pub selected_path: Option<String>,
}

pub fn draft_options(
    paths: &Paths,
    engine: &str,
    model: &str,
    assignments: Option<&BTreeMap<String, String>>,
    engine_draft: Option<&str>,
) -> DraftOptionsView {
    let layout = pack_layout(paths, engine);
    let assembly = resolved_assembly(paths, model);
    let shared = crate::sharing::shared_model(paths, model);
    let local_path = crate::engine::store::model_path(paths, engine, layout, model);

    let engine_auto = engine_draft
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|value| resolve_draft_value(paths, engine, layout, value, false));
    let model_auto = if let Some(assembly) = assembly.as_ref() {
        draft_child(assembly)
    } else if let Some(shared) = shared.as_ref() {
        shared.draft.clone()
    } else if local_path.exists() {
        draft_child(&local_path)
    } else {
        None
    };
    let standalone_auto = if model_auto.is_none() {
        matching_installed_draft(paths, engine, layout, model)
    } else {
        None
    };
    let (automatic, auto_kind) = if let Some(path) = engine_auto {
        (Some(path), "engine")
    } else if let Some(path) = model_auto {
        (
            Some(path),
            if assembly.is_some() {
                "assembly"
            } else if shared.is_some() {
                "shared"
            } else {
                "model"
            },
        )
    } else if let Some(path) = standalone_auto {
        (Some(path), "installed")
    } else {
        (None, "model")
    };
    let automatic_view = automatic.as_ref().map(|path| DraftOptionView {
        id: "auto".into(),
        label: match auto_kind {
            "engine" => "引擎设置的草稿头",
            "assembly" => "装配内置草稿头",
            "shared" => "共享权重自带草稿头",
            "installed" => "已安装的草稿头",
            _ => "模型自带草稿头",
        }
        .into(),
        path: path.display().to_string(),
        kind: auto_kind.into(),
        bytes: directory_size(path),
    });

    let assembly_target = assembly
        .as_ref()
        .and_then(|assembly| splash_launch_files(&assembly.join("target")));
    let editable = engine == "splash"
        && (if assembly.is_some() {
            assembly_target.is_some()
        } else {
            shared.is_some() || local_path.exists()
        });
    let choice = draft_choice(assignments, model);
    let resolved_custom = match &choice {
        DraftChoice::Custom(value) => resolve_draft_value(paths, engine, layout, value, true)
            .map(|path| path.display().to_string()),
        _ => None,
    };
    let missing_custom = matches!(choice, DraftChoice::Custom(_)) && resolved_custom.is_none();
    let (current, selected_path) = match &choice {
        DraftChoice::Auto => ("auto".to_string(), None),
        DraftChoice::Off => ("off".to_string(), None),
        DraftChoice::Custom(_) => ("custom".to_string(), resolved_custom),
    };
    let note = if engine != "splash" {
        Some("只有 Splash 把草稿头作为 --draft 启动参数。".to_string())
    } else if assembly.is_some() && !editable {
        Some("装配里没有可重新准备的 target 目录，只能使用内置草稿头。".to_string())
    } else if assembly.is_some() {
        Some("「自动」直接加载 Splash 已准备的装配；选择关闭或其它草稿头时，会用装配里的 target 重新准备一次，再按 --draft 启动。".to_string())
    } else if !editable {
        Some("找不到模型目录，无法绑定草稿头。".to_string())
    } else if missing_custom {
        Some("绑定的草稿头已经找不到；重新选择或保存「自动」会回退到模型自带草稿头。".to_string())
    } else {
        None
    };

    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    // The model's own draft child and an assembly's baked-in head are already
    // represented by the automatic row, so they are not repeated. A standalone
    // repository installed from the model square is different: list it too, so
    // a freshly downloaded head is visible and can be pinned explicitly.
    if let Some(path) = automatic.as_ref().filter(|_| auto_kind != "installed") {
        seen.insert(path.clone());
    }
    let mut options = Vec::new();
    for row in installed_models_with_drafts(paths, engine, layout) {
        let row_path = PathBuf::from(&row.path);
        let draft_row = is_draft_model(&row.id) || is_marked_draft(&row_path);
        let candidate = if draft_row {
            draft_directory(&row_path)
        } else {
            draft_child(&row_path)
        };
        let Some(candidate) = candidate else {
            continue;
        };
        if !seen.insert(candidate.clone()) {
            continue;
        }
        options.push(DraftOptionView {
            id: candidate.display().to_string(),
            label: if draft_row {
                row.id.clone()
            } else {
                format!("{} 的草稿头", row.id)
            },
            path: candidate.display().to_string(),
            kind: if draft_row { "installed" } else { "model" }.into(),
            bytes: directory_size(&candidate),
        });
    }
    if let Some(path) = selected_path.as_ref().map(PathBuf::from) {
        let display = path.display().to_string();
        if is_draft_directory(&path) && !options.iter().any(|option| option.path == display) {
            options.push(DraftOptionView {
                id: display.clone(),
                label: "当前绑定".into(),
                path: display,
                kind: "current".into(),
                bytes: directory_size(&path),
            });
        }
    }

    DraftOptionsView {
        model: model.to_string(),
        editable,
        note,
        automatic: automatic_view,
        options,
        current,
        selected_path,
    }
}

pub fn directory_size(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            total = total.saturating_add(directory_size(&entry.path()));
        } else if let Ok(metadata) = entry.metadata() {
            total = total.saturating_add(metadata.len());
        }
    }
    total
}

pub fn model_argument(
    _descriptor: &EngineDescriptor,
    manifest: &Manifest,
    selected: &str,
    path: &Path,
) -> String {
    match manifest.model_argument() {
        "path" => path.display().to_string(),
        "id" => selected.to_string(),
        _ => {
            if selected.contains("--") {
                selected.to_string()
            } else if paths::is_safe_repository(selected) {
                paths::model_folder_name(selected)
            } else {
                selected.to_string()
            }
        }
    }
}

/// Chip, core count, total RAM and the OS version never change while the app
/// runs, yet `state.snapshot()` is rebuilt on every refresh and page load. Cache
/// them so a snapshot no longer spawns `sw_vers` or rescans every CPU.
fn platform_profile() -> &'static Hardware {
    static PROFILE: std::sync::LazyLock<Hardware> = std::sync::LazyLock::new(|| {
        let mut system = sysinfo::System::new();
        system.refresh_memory();
        system.refresh_cpu_all();
        let brand = system
            .cpus()
            .first()
            .map(|cpu| cpu.brand().trim().to_string())
            .unwrap_or_default();
        let chip = if brand.is_empty() {
            "Apple Silicon".to_string()
        } else {
            brand
        };
        Hardware {
            chip,
            cpu_cores: system.cpus().len(),
            memory_bytes: system.total_memory(),
            disk_free_bytes: 0,
            platform: format!("macOS {}", os_version()),
        }
    });
    &PROFILE
}

pub fn hardware() -> Hardware {
    let mut profile = platform_profile().clone();
    // Free disk space is the one field that actually moves.
    profile.disk_free_bytes = disk_free();
    profile
}

/// Machine-wide memory usage, refreshed on demand for the overview card.
pub fn system_memory_usage() -> SystemMemoryUsage {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    SystemMemoryUsage {
        used_bytes: system.used_memory(),
        total_bytes: system.total_memory(),
    }
}

fn disk_free() -> u64 {
    let paths = Paths::discover();
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    let c_path = std::ffi::CString::new(paths.support.display().to_string())
        .unwrap_or_else(|_| std::ffi::CString::new("/").unwrap());
    unsafe {
        if libc::statvfs(c_path.as_ptr(), stats.as_mut_ptr()) == 0 {
            let stats = stats.assume_init();
            return (stats.f_bavail as u64).saturating_mul(stats.f_frsize);
        }
    }
    0
}

fn os_version() -> String {
    let output = std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output();
    output
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().to_string())
        .unwrap_or_else(|| "26".into())
}

pub fn recommendations(
    paths: &Paths,
    packs: &crate::engine::store::InstalledPacks,
    engine: &str,
) -> Vec<Recommendation> {
    let Some(pack) = packs.latest(engine) else {
        return Vec::new();
    };
    match engine {
        "splash" => splash_recommendations(paths, pack),
        "mtplx" => mtplx_recommendations(paths, pack),
        _ => Vec::new(),
    }
}

fn splash_recommendations(paths: &Paths, pack: &InstalledPack) -> Vec<Recommendation> {
    let path = pack.root.join("install/suggested-models.tsv");
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let memory_gb = (hardware().memory_bytes as f64 / 1_073_741_824.0).floor() as u32;
    let installed = installed_model_ids(paths, "splash", ModelLayout::Nested);
    let mut best: std::collections::BTreeMap<String, Recommendation> = Default::default();
    for row in text.lines() {
        let row = row.trim();
        if row.is_empty() || row.starts_with('#') {
            continue;
        }
        let columns: Vec<&str> = row.split('\t').collect();
        if columns.len() < 5 {
            continue;
        }
        let Ok(min_memory) = columns[2].trim().parse::<u32>() else {
            continue;
        };
        if min_memory > memory_gb {
            continue;
        }
        let id = columns[0].trim().to_string();
        let name = columns[1].trim().to_string();
        let size = columns[3].trim().parse::<u32>().unwrap_or(0);
        let detail = columns[4].trim().to_string();
        let entry = Recommendation {
            installed: installed.iter().any(|model| model == &id)
                || installed
                    .iter()
                    .any(|model| model.replace('/', "--") == paths::model_folder_name(&id)),
            variant: id
                .split_once(':')
                .map(|(_, variant)| variant.to_string())
                .filter(|variant| !variant.is_empty()),
            quant: quant_token(&name).or_else(|| quant_token(&id)),
            repo: id.clone(),
            id,
            engine: "splash".into(),
            name,
            detail,
            memory_gb: min_memory,
            size_gb: size,
        };
        let replace = best
            .get(&entry.name)
            .map(|current| entry.memory_gb > current.memory_gb)
            .unwrap_or(true);
        if replace {
            best.insert(entry.name.clone(), entry);
        }
    }
    let mut rows: Vec<Recommendation> = best.into_values().collect();
    rows.sort_by(|left, right| {
        right
            .memory_gb
            .cmp(&left.memory_gb)
            .then_with(|| left.name.cmp(&right.name))
    });
    rows
}

fn mtplx_recommendations(paths: &Paths, pack: &InstalledPack) -> Vec<Recommendation> {
    let catalog_path = pack
        .root
        .join("python/lib/python3.13/site-packages/mtplx/model_catalog.py");
    let Ok(text) = std::fs::read_to_string(catalog_path) else {
        return Vec::new();
    };
    let hw = hardware();
    let memory_gib = hw.memory_bytes as f64 / 1_073_741_824.0;
    let tier = chip_tier(&hw.chip);
    let installed = installed_model_ids(paths, "mtplx", ModelLayout::Flat);
    let mut rows = Vec::new();
    for block in text.split("CatalogModel(").skip(1) {
        let block = block.split("\n    ),").next().unwrap_or(block);
        let Some(id) = py_string(block, "id") else {
            continue;
        };
        let Some(hf_model_id) = py_string(block, "hf_model_id") else {
            continue;
        };
        let Some(peak) = py_number(block, "peak_memory_gib") else {
            continue;
        };
        if peak * 1.5 + 5.0 > memory_gib {
            continue;
        }
        let tier_constant = match tier {
            "modern" => "MODERN_TIER",
            "legacy" => "LEGACY_TIER",
            "intel" => "INTEL_TIER",
            _ => "",
        };
        if !tier_constant.is_empty() && !block.contains(tier_constant) {
            continue;
        }
        let display_name = py_string(block, "display_name").unwrap_or_else(|| id.clone());
        let detail = py_string(block, "detail").unwrap_or_default();
        let quant = detail
            .split_whitespace()
            .next()
            .filter(|value| value.contains("bit"))
            .map(str::to_string);
        let size_bytes = py_number(block, "size_bytes").unwrap_or(0.0);
        let folder = paths::model_folder_name(&hf_model_id);
        rows.push(Recommendation {
            id: folder.clone(),
            engine: "mtplx".into(),
            name: display_name,
            detail,
            memory_gb: peak.ceil() as u32,
            size_gb: (size_bytes / 1_073_741_824.0).ceil() as u32,
            installed: installed.iter().any(|model| model == &folder),
            repo: hf_model_id.clone(),
            variant: None,
            quant,
        });
    }
    rows.sort_by_key(|left| left.memory_gb);
    rows
}

fn chip_tier(chip: &str) -> &'static str {
    let upper = chip.to_ascii_uppercase();
    if upper.contains("M3") || upper.contains("M4") || upper.contains("M5") {
        "modern"
    } else if upper.contains("M1") || upper.contains("M2") {
        "legacy"
    } else if upper.contains("INTEL") {
        "intel"
    } else {
        "modern"
    }
}

fn py_string(block: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=\"");
    let start = block.find(&needle)? + needle.len();
    let rest = &block[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn py_number(block: &str, key: &str) -> Option<f64> {
    let needle = format!("{key}=");
    let start = block.find(&needle)? + needle.len();
    let rest = &block[start..];
    let end = rest
        .find(|ch: char| !(ch.is_ascii_digit() || ch == '.' || ch == '_'))
        .unwrap_or(rest.len());
    rest[..end].replace('_', "").parse().ok()
}

/// Both roots Splash models can live in: MINA's own model root first, then
/// the pack's own data root. A build MINA downloads for the local profile
/// is written under the first; models Splash itself installed stay under the
/// second.
pub fn splash_model_roots(paths: &Paths) -> Vec<std::path::PathBuf> {
    let local = paths.models_dir("splash");
    let legacy = paths.splash_models_dir();
    if local == legacy {
        vec![local]
    } else {
        vec![local, legacy]
    }
}

/// The prepared Splash assembly for a hub id, if the pack already installed it.
pub fn resolved_assembly(paths: &Paths, model: &str) -> Option<std::path::PathBuf> {
    for root in splash_model_roots(paths) {
        for folder in [".resolved", ".selections"] {
            let dir = root.join(folder);
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(path.join("model.json")) else {
                    continue;
                };
                let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
                    continue;
                };
                if value.get("model").and_then(serde_json::Value::as_str) == Some(model) {
                    return Some(path);
                }
            }
        }
    }
    None
}

pub fn path_within_models(paths: &Paths, target: &Path) -> bool {
    paths::contains(target, &paths.models_root())
        || paths::contains(target, &paths.splash_models_dir())
}

pub fn remove_model(paths: &Paths, engine: &str, model: &str) -> Result<(), String> {
    if engine == "splash" {
        return remove_splash_model(paths, model);
    }
    let pack_layout = pack_layout(paths, engine);
    let path = crate::engine::store::model_path(paths, engine, pack_layout, model);
    if !path_within_models(paths, &path) {
        return Err("模型路径不在模型目录内".into());
    }
    if !path.exists() {
        return Err(format!("找不到要删除的权重目录：{}", path.display()));
    }
    let shared = crate::sharing::is_shared_link(&path, &paths.shared_models_dir());
    if shared {
        // Never touch the shared copy when unlinking an engine: remove this
        // engine's link, then drop only its authorization.
        std::fs::remove_file(&path).map_err(|error| error.to_string())?;
        crate::sharing::revoke(paths, model, engine)?;
        return Ok(());
    }
    if paths::contains(&path, &paths.shared_models_dir()) {
        return Err("这是共享副本，请在共享模型里删除".into());
    }
    std::fs::remove_dir_all(&path).map_err(|error| error.to_string())
}

/// Splash's installer owns the model layout: a repository becomes a selection
/// symlink into an assembly under `.resolved/<hash>` (or `.selections/<hash>`)
/// whose files the Hub cache holds. `model_path` only knows the flat/nested
/// convention, so the pack's own installer removes the installation, including
/// the cache files nothing else uses.
fn remove_splash_model(paths: &Paths, model: &str) -> Result<(), String> {
    let models = paths.engine_models_dir("splash");
    let installer_error = match run_splash_installer(paths, &models, model) {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    // An assembly whose selection link is already gone (an interrupted
    // install, or the native app's leftover) has nothing the installer can
    // unlink; delete the assembly and its dangling links directly.
    if remove_splash_assemblies(paths, &models, model)? {
        return Ok(());
    }
    // Older builds copied a repository into the nested layout instead of
    // preparing an assembly; delete that directory too.
    if remove_splash_directory(paths, &models, model)? {
        return Ok(());
    }
    Err(installer_error)
}

fn remove_splash_directory(paths: &Paths, models: &Path, model: &str) -> Result<bool, String> {
    let mut candidates = vec![models.join(model)];
    let base = paths::repository_base(model);
    let layout_path = crate::engine::store::model_path(paths, "splash", ModelLayout::Nested, base);
    if !candidates.contains(&layout_path) {
        candidates.push(layout_path);
    }
    for path in candidates {
        let inside = splash_model_roots(paths)
            .iter()
            .any(|root| paths::contains(&path, root));
        if !inside || !path.exists() {
            continue;
        }
        std::fs::remove_dir_all(&path).map_err(|error| error.to_string())?;
        return Ok(true);
    }
    Ok(false)
}

fn run_splash_installer(paths: &Paths, models: &Path, model: &str) -> Result<(), String> {
    let packs = crate::engine::store::InstalledPacks::scan(paths);
    let pack = packs
        .latest("splash")
        .ok_or_else(|| "Splash 还没有安装运行时 pack".to_string())?;
    let python = pack.root.join("python/bin/python3");
    if !python.exists() {
        return Err("Splash pack 里找不到 python/bin/python3".into());
    }
    let output = std::process::Command::new(&python)
        .arg("-u")
        .arg("install/models.py")
        // Selection options before the subcommand: argparse gives everything
        // after `remove` to the subparser, which only knows its own flags.
        .arg("--models")
        .arg(models)
        .arg("--model")
        .arg(model)
        .arg("remove")
        .current_dir(&pack.root)
        .output()
        .map_err(|error| format!("启动 Splash 安装器失败：{error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = stderr
        .lines()
        .last()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .unwrap_or("查看日志");
    Err(format!("Splash 安装器未能删除：{detail}"))
}

fn splash_record_model(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("model.json")).ok()?;
    let value = serde_json::from_str::<serde_json::Value>(&text).ok()?;
    value
        .get("model")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

fn remove_splash_assemblies(paths: &Paths, models: &Path, model: &str) -> Result<bool, String> {
    let mut roots = splash_model_roots(paths);
    if !roots.iter().any(|root| root == models) {
        roots.push(models.to_path_buf());
    }
    // The assemblies first, so their symlinks can still be resolved.
    let mut assemblies: Vec<PathBuf> = Vec::new();
    for root in &roots {
        for folder in [".resolved", ".selections"] {
            let Ok(entries) = std::fs::read_dir(root.join(folder)) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() || splash_record_model(&path).as_deref() != Some(model) {
                    continue;
                }
                if !paths::contains(&path, root) {
                    continue;
                }
                assemblies.push(path);
            }
        }
    }
    if assemblies.is_empty() {
        return Ok(false);
    }
    let targets: Vec<PathBuf> = assemblies
        .iter()
        .filter_map(|path| path.canonicalize().ok())
        .collect();
    // Selection links live one level down (`owner/repo[:variant]`), plus the
    // hashed ones under `.selections`; drop every link that pointed at the
    // assemblies before the assemblies themselves.
    for root in &roots {
        let Ok(owners) = std::fs::read_dir(root) else {
            continue;
        };
        for owner in owners.flatten() {
            let owner_path = owner.path();
            if clean_name(&owner_path).is_none() || !owner_path.is_dir() {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&owner_path) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_symlink() {
                    continue;
                }
                let Ok(target) = path.canonicalize() else {
                    continue;
                };
                if targets.contains(&target) {
                    std::fs::remove_file(&path).map_err(|error| error.to_string())?;
                }
            }
        }
    }
    for path in assemblies {
        if path.is_symlink() {
            std::fs::remove_file(&path).map_err(|error| error.to_string())?;
        } else {
            std::fs::remove_dir_all(&path).map_err(|error| error.to_string())?;
        }
    }
    Ok(true)
}

pub fn pack_layout(paths: &Paths, engine: &str) -> ModelLayout {
    let packs = crate::engine::store::InstalledPacks::scan(paths);
    packs
        .latest(engine)
        .map(|pack| pack.descriptor().model_layout)
        .unwrap_or_else(|| crate::engine::descriptor::descriptor(engine).model_layout)
}

/// Find which engine owns a model id. The active engine is preferred so a
/// model installed in two layouts still routes to the one serving requests.
pub fn resolve_engine(
    paths: &Paths,
    model: &str,
    active: Option<&str>,
) -> Option<(String, ModelLayout)> {
    let packs = crate::engine::store::InstalledPacks::scan(paths);
    let mut candidates: Vec<String> = packs.by_engine.keys().cloned().collect();
    if let Some(active) = active {
        candidates.sort_by_key(|id| if id == active { 0 } else { 1 });
    }
    for id in candidates {
        let layout = packs
            .latest(&id)
            .map(|pack| pack.descriptor().model_layout)
            .unwrap_or(ModelLayout::Flat);
        let path = crate::engine::store::model_path(paths, &id, layout, model);
        if path.exists() {
            return Some((id, layout));
        }
        let ids = installed_model_ids(paths, &id, layout);
        if ids.iter().any(|item| item == model) {
            return Some((id, layout));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_downloads_are_not_listed_as_installed() {
        let (root, paths) = temp_paths();
        let model = paths.engine_models_dir("omlx").join("acme--partial");
        std::fs::create_dir_all(&model).unwrap();
        std::fs::write(model.join("model.safetensors"), b"partial").unwrap();
        std::fs::write(
            model.join(crate::downloads::INCOMPLETE_MARKER),
            b"downloading",
        )
        .unwrap();
        assert!(installed_models(&paths, "omlx", ModelLayout::Flat).is_empty());
        std::fs::remove_file(model.join(crate::downloads::INCOMPLETE_MARKER)).unwrap();
        assert_eq!(
            installed_models(&paths, "omlx", ModelLayout::Flat)
                .first()
                .map(|row| row.id.as_str()),
            Some("acme--partial")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn quant_tokens_are_recognized() {
        assert_eq!(
            quant_token("Qwen3.8-27B-GGUF:UD-Q4_K_M").as_deref(),
            Some("UD-Q4_K_M")
        );
        assert_eq!(quant_token("Qwen3.8-27B-4bit").as_deref(), Some("4-bit"));
    }

    #[test]
    fn splash_scans_its_own_root_and_the_pack_root() {
        let (root, paths) = temp_paths();
        let local = paths.models_dir("splash").join("acme/local");
        let legacy = paths.splash_models_dir().join("acme/legacy");
        for directory in [&local, &legacy] {
            std::fs::create_dir_all(directory).unwrap();
            std::fs::write(directory.join("model.gguf"), b"weights").unwrap();
        }
        let ids: Vec<String> = installed_models(&paths, "splash", ModelLayout::Nested)
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert!(ids.contains(&"acme/local".to_string()), "{ids:?}");
        assert!(ids.contains(&"acme/legacy".to_string()), "{ids:?}");
        assert_eq!(
            crate::engine::store::model_path(&paths, "splash", ModelLayout::Nested, "acme/legacy"),
            legacy
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn splash_removal_deletes_an_assembly_and_its_selection_link() {
        let (root, paths) = temp_paths();
        let models = paths.engine_models_dir("splash");
        let assembly = models.join(".resolved/deadbeef");
        std::fs::create_dir_all(&assembly).unwrap();
        std::fs::write(assembly.join("model.json"), br#"{"model":"acme/repo:Q4"}"#).unwrap();
        std::fs::write(assembly.join("config.json"), b"{}").unwrap();
        let selection = models.join("acme/repo:Q4");
        std::fs::create_dir_all(selection.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&assembly, &selection).unwrap();

        remove_model(&paths, "splash", "acme/repo:Q4").unwrap();

        assert!(!assembly.exists());
        assert!(std::fs::symlink_metadata(&selection).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn splash_removal_deletes_legacy_nested_directory() {
        let (root, paths) = temp_paths();
        let model = paths.engine_models_dir("splash").join("acme/repo:Q4");
        std::fs::create_dir_all(&model).unwrap();
        std::fs::write(model.join("model.gguf"), b"weights").unwrap();

        remove_model(&paths, "splash", "acme/repo:Q4").unwrap();

        assert!(!model.exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn tts_checkpoints_are_speech_not_chat() {
        let root = std::env::temp_dir().join(format!("flashcat-tts-{}", uuid::Uuid::new_v4()));
        let model = root.join("Qwen3-TTS-12Hz-1.7B-VoiceDesign-8bit");
        std::fs::create_dir_all(&model).unwrap();
        std::fs::write(
            model.join("config.json"),
            br#"{"model_type":"qwen3_tts","tts_model_type":"voice_design"}"#,
        )
        .unwrap();
        std::fs::write(model.join("model.safetensors"), b"tts").unwrap();
        assert_eq!(model_capabilities(&model, "Qwen3-TTS"), vec!["speech"]);
        assert_eq!(
            model_capabilities(&model, "Kokoro-82M")
                .first()
                .map(String::as_str),
            Some("speech")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    fn temp_paths() -> (PathBuf, Paths) {
        let root = std::env::temp_dir().join(format!("flashcat-draft-{}", uuid::Uuid::new_v4()));
        let support = root.join("support");
        std::fs::create_dir_all(&support).unwrap();
        let paths = Paths {
            home: root.clone(),
            support,
            logs: root.join("logs"),
        };
        (root, paths)
    }

    fn write_draft(path: &Path) {
        std::fs::create_dir_all(path).unwrap();
        std::fs::write(path.join("config.json"), br#"{"model_type":"dflash2"}"#).unwrap();
        std::fs::write(path.join("model.safetensors"), b"draft").unwrap();
    }

    #[test]
    fn draft_choice_understands_aliases_and_explicit_off() {
        let mut assignments = BTreeMap::new();
        assignments.insert("acme--main".into(), "/tmp/draft".into());
        assert_eq!(
            draft_choice(Some(&assignments), "acme/main"),
            DraftChoice::Custom("/tmp/draft".into())
        );

        assignments.insert("acme/main".into(), String::new());
        assert_eq!(
            draft_choice(Some(&assignments), "acme/main"),
            DraftChoice::Off
        );

        let mut stored = Some(assignments);
        apply_draft_choice(&mut stored, "acme/main", &DraftChoice::Auto);
        assert!(stored.is_none());
    }

    #[test]
    fn draft_rows_are_hidden_but_offered_as_draft_options() {
        let (root, paths) = temp_paths();
        let main = paths.models_dir("splash").join("acme/main");
        std::fs::create_dir_all(&main).unwrap();
        std::fs::write(main.join("model.gguf"), b"main").unwrap();
        write_draft(&main.join("draft"));
        let standalone = paths.models_dir("splash").join("acme/DFlash2-Draft");
        write_draft(&standalone);

        let all = installed_models_with_drafts(&paths, "splash", ModelLayout::Nested);
        assert_eq!(all.len(), 2);
        let visible = installed_models(&paths, "splash", ModelLayout::Nested);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, "acme/main");

        let options = draft_options(&paths, "splash", "acme/main", None, None);
        assert!(options.editable);
        assert_eq!(options.current, "auto");
        assert_eq!(
            options.automatic.as_ref().map(|option| option.path.clone()),
            Some(main.join("draft").display().to_string())
        );
        assert!(options.options.iter().any(|option| {
            option.path == standalone.display().to_string() && option.kind == "installed"
        }));

        let mut assignments = None;
        apply_draft_choice(&mut assignments, "acme/main", &DraftChoice::Off);
        let off = draft_options(&paths, "splash", "acme/main", assignments.as_ref(), None);
        assert_eq!(off.current, "off");

        apply_draft_choice(
            &mut assignments,
            "acme/main",
            &DraftChoice::Custom(standalone.display().to_string()),
        );
        let custom = draft_options(&paths, "splash", "acme/main", assignments.as_ref(), None);
        assert_eq!(custom.current, "custom");
        assert_eq!(
            custom.selected_path.as_deref(),
            Some(standalone.display().to_string().as_str())
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn marked_draft_is_hidden_and_offered_without_a_dflash_name() {
        let (root, paths) = temp_paths();
        let main = paths.models_dir("splash").join("acme/main");
        std::fs::create_dir_all(&main).unwrap();
        std::fs::write(main.join("model.gguf"), b"main").unwrap();
        let head = paths.models_dir("splash").join("acme/release-head");
        write_draft(&head);
        std::fs::write(head.join(crate::downloads::DRAFT_MARKER), b"dflash2").unwrap();

        let visible = installed_models(&paths, "splash", ModelLayout::Nested);
        assert_eq!(visible.len(), 1, "{visible:?}");
        assert_eq!(visible[0].id, "acme/main");

        let options = draft_options(&paths, "splash", "acme/main", None, None);
        assert!(options.options.iter().any(|option| {
            option.path == head.display().to_string() && option.kind == "installed"
        }));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn splash_arguments_respect_auto_off_and_custom_draft() {
        let (root, paths) = temp_paths();
        let main = paths.models_dir("splash").join("acme/main");
        std::fs::create_dir_all(&main).unwrap();
        std::fs::write(main.join("model.gguf"), b"main").unwrap();
        std::fs::write(main.join("mmproj-model.gguf"), b"vision").unwrap();
        write_draft(&main.join("draft"));
        let standalone = paths.models_dir("splash").join("acme/DFlash2-Draft");
        write_draft(&standalone);

        let files = splash_launch_files(&main).unwrap();
        let (args, _) = splash_launch_arguments(
            &paths,
            "splash",
            ModelLayout::Nested,
            "acme/main",
            &files,
            &DraftChoice::Auto,
            None,
            true,
            false,
        );
        assert!(args.iter().any(|arg| arg == "--target"));
        assert!(args.iter().any(|arg| arg == "--mmproj"));
        assert!(args.contains(&main.join("draft").display().to_string()));

        let (args, _) = splash_launch_arguments(
            &paths,
            "splash",
            ModelLayout::Nested,
            "acme/main",
            &files,
            &DraftChoice::Off,
            Some("/ignored"),
            true,
            false,
        );
        assert!(!args.iter().any(|arg| arg == "--draft"));

        let (args, warning) = splash_launch_arguments(
            &paths,
            "splash",
            ModelLayout::Nested,
            "acme/main",
            &files,
            &DraftChoice::Custom(standalone.display().to_string()),
            None,
            true,
            false,
        );
        assert!(warning.is_none());
        assert!(args.contains(&standalone.display().to_string()));

        let (args, _) = splash_launch_arguments(
            &paths,
            "splash",
            ModelLayout::Nested,
            "acme/main",
            &files,
            &DraftChoice::Auto,
            None,
            false,
            false,
        );
        assert!(!args.iter().any(|arg| arg == "--draft"));

        let (args, _) = splash_launch_arguments(
            &paths,
            "splash",
            ModelLayout::Nested,
            "acme/main",
            &files,
            &DraftChoice::Auto,
            None,
            true,
            true,
        );
        assert!(!args.iter().any(|arg| arg == "--mmproj"));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn auto_finds_an_installed_draft_of_the_same_family() {
        let (root, paths) = temp_paths();
        let model = "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-IQ3_S";
        let main = paths.models_dir("splash").join(model);
        std::fs::create_dir_all(&main).unwrap();
        std::fs::write(
            main.join("Qwen4-35B-A3B-GSQ-RCO-IQ3_S-00001-of-00002.gguf"),
            b"main",
        )
        .unwrap();
        let head = paths
            .models_dir("splash")
            .join("RadixArk/Qwen4-35B-A3B-Dflash2");
        write_draft(&head);
        // Other families, and a longer name that only shares a prefix, are
        // not this model's draft.
        write_draft(&paths.models_dir("splash").join("acme/Qwen3.8-27B-DFlash2"));
        write_draft(
            &paths
                .models_dir("splash")
                .join("acme/Qwen4-35B-A3BX-Dflash2"),
        );

        let files = splash_launch_files(&main).unwrap();
        let (args, warning) = splash_launch_arguments(
            &paths,
            "splash",
            ModelLayout::Nested,
            model,
            &files,
            &DraftChoice::Auto,
            None,
            true,
            false,
        );
        assert!(warning.is_none());
        let index = args.iter().position(|arg| arg == "--draft").unwrap();
        assert_eq!(args[index + 1], head.display().to_string());

        let (args, _) = splash_launch_arguments(
            &paths,
            "splash",
            ModelLayout::Nested,
            model,
            &files,
            &DraftChoice::Off,
            None,
            true,
            false,
        );
        assert!(!args.iter().any(|arg| arg == "--draft"));

        let options = draft_options(&paths, "splash", model, None, None);
        let automatic = options.automatic.as_ref().unwrap();
        assert_eq!(automatic.path, head.display().to_string());
        assert_eq!(automatic.kind, "installed");
        assert_eq!(automatic.label, "已安装的草稿头");
        assert!(
            options
                .options
                .iter()
                .any(|option| option.path == head.display().to_string()),
            "{options:?}"
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn auto_matches_the_ornith_head_for_the_qwen3_5_family() {
        let (root, paths) = temp_paths();
        let model = "mradermacher/Qwen3.5-122B-A10B-GGUF";
        let main = paths.models_dir("splash").join(model);
        std::fs::create_dir_all(&main).unwrap();
        std::fs::write(main.join("Qwen3.5-122B-A10B-Q4_K_M.gguf"), b"main").unwrap();
        let head = paths
            .models_dir("splash")
            .join("incoai/Ornith-1.5-122B-DFlash2");
        write_draft(&head);

        let files = splash_launch_files(&main).unwrap();
        let (args, _) = splash_launch_arguments(
            &paths,
            "splash",
            ModelLayout::Nested,
            model,
            &files,
            &DraftChoice::Auto,
            None,
            true,
            false,
        );
        let index = args.iter().position(|arg| arg == "--draft").unwrap();
        assert_eq!(args[index + 1], head.display().to_string());

        // The head serves its own family only.
        assert!(matching_installed_draft(
            &paths,
            "splash",
            ModelLayout::Nested,
            "acme/Qwen4-35B-A3B-GSQ"
        )
        .is_none());

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_custom_draft_falls_back_to_the_model_draft() {
        let (root, paths) = temp_paths();
        let main = paths.models_dir("splash").join("acme/main");
        std::fs::create_dir_all(&main).unwrap();
        write_draft(&main.join("draft"));
        let files = splash_launch_files(&main).unwrap();
        let (draft, warning) = resolve_draft_choice(
            &paths,
            "splash",
            ModelLayout::Nested,
            &DraftChoice::Custom("/missing".into()),
            None,
            files.draft.clone(),
        );
        assert_eq!(draft, files.draft);
        assert!(warning.is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn assembly_draft_can_be_overridden_through_its_target() {
        let (root, paths) = temp_paths();
        let assembly = paths.models_dir("splash").join(".resolved/hash");
        std::fs::create_dir_all(assembly.join("target")).unwrap();
        std::fs::write(assembly.join("target/model.gguf"), b"main").unwrap();
        std::fs::write(assembly.join("model.json"), r#"{"model":"acme/assembly"}"#).unwrap();
        write_draft(&assembly.join("draft"));

        let options = draft_options(&paths, "splash", "acme/assembly", None, None);
        assert!(options.editable);
        assert!(options.note.is_some());
        assert_eq!(
            options.automatic.as_ref().map(|option| option.path.clone()),
            Some(assembly.join("draft").display().to_string())
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
