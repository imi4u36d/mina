// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! One copy of the weights, many engines.
//!
//! `model-shares.json` maps a repository (`owner/repo`) to the engines that may
//! see it. The durable files live in `support/shared-models/owner--repo`; a
//! flat engine gets a symlink with its own folder name, a nested engine gets
//! `owner/repo`. Splash is the exception: it reads the shared path directly
//! through `--target`, so it never gets a link.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::engine::descriptor::ModelLayout;
use crate::paths::{self, Paths};
use crate::state::AppState;

pub type ShareTable = BTreeMap<String, BTreeSet<String>>;

pub struct SharedModel {
    pub path: PathBuf,
    pub target: PathBuf,
    pub draft: Option<PathBuf>,
    pub bytes: u64,
}

pub fn canonical(model: &str) -> String {
    let base = paths::repository_base(model);
    if base.contains("--") && !base.contains('/') {
        base.replace("--", "/")
    } else {
        base.to_string()
    }
}

pub fn folder(repo: &str) -> String {
    let name = paths::model_folder_name(&canonical(repo));
    if name.is_empty() || name == "." || name == ".." {
        return ".invalid-model".into();
    }
    name
}

pub fn shared_path(paths: &Paths, repo: &str) -> PathBuf {
    let repo = canonical(repo);
    if !paths::is_safe_repository(&repo) {
        // Never let an id like `.` or `..` resolve to the shared root itself.
        return paths.shared_models_dir().join(".invalid-model");
    }
    paths.shared_models_dir().join(folder(&repo))
}

pub fn shared_model(paths: &Paths, repo: &str) -> Option<SharedModel> {
    if !paths::is_safe_repository(&canonical(repo)) {
        return None;
    }
    let root = shared_path(paths, repo);
    let fallback = root.clone();
    if !root.is_dir() {
        return None;
    }
    let mut target = None;
    let mut files: Vec<PathBuf> = std::fs::read_dir(&root)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    files.sort();
    for path in files {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let lower = name.to_ascii_lowercase();
        if lower.contains("mmproj") && lower.ends_with(".gguf") {
            continue;
        } else if lower.ends_with(".gguf") && !lower.contains("projector") && target.is_none() {
            target = Some(path);
        }
    }
    let draft = crate::models::draft_child(&root);
    let bytes = crate::models::directory_size(&root);
    Some(SharedModel {
        path: root,
        target: target.unwrap_or_else(|| fallback.clone()),
        draft,
        bytes,
    })
}

pub fn table(paths: &Paths) -> ShareTable {
    let Ok(text) = std::fs::read_to_string(paths.model_shares_file()) else {
        return BTreeMap::new();
    };
    let Ok(raw) = serde_json::from_str::<BTreeMap<String, Vec<String>>>(&text) else {
        return BTreeMap::new();
    };
    raw.into_iter()
        .filter(|(repo, _)| {
            let canonical = canonical(repo);
            crate::paths::is_safe_repository(&canonical)
        })
        .map(|(repo, engines)| {
            let engines: BTreeSet<String> = engines
                .into_iter()
                .filter(|engine| {
                    crate::engine::descriptor::catalog_ids().contains(&engine.as_str())
                })
                .collect();
            (canonical(&repo), engines)
        })
        .filter(|(_, engines)| !engines.is_empty())
        .collect()
}

fn write_table(paths: &Paths, table: &ShareTable) -> Result<(), String> {
    let mut raw = BTreeMap::new();
    for (repo, engines) in table {
        if !engines.is_empty() {
            raw.insert(
                repo.clone(),
                crate::engine::descriptor::catalog_ids()
                    .into_iter()
                    .filter(|engine| engines.contains(*engine))
                    .map(str::to_string)
                    .collect::<Vec<_>>(),
            );
        }
    }
    if let Some(parent) = paths.model_shares_file().parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_string_pretty(&raw).map_err(|error| error.to_string())?;
    let temporary = paths.model_shares_file().with_extension("json.tmp");
    std::fs::write(&temporary, text).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, paths.model_shares_file()).map_err(|error| error.to_string())
}

pub fn engines_for(paths: &Paths, repo: &str) -> BTreeSet<String> {
    table(paths)
        .get(&canonical(repo))
        .cloned()
        .unwrap_or_default()
}

pub fn is_shared(paths: &Paths, repo: &str) -> bool {
    paths::is_safe_repository(&canonical(repo)) && shared_path(paths, repo).is_dir()
}

pub fn visible(paths: &Paths, repo: &str, engine: &str) -> bool {
    is_shared(paths, repo) && engines_for(paths, repo).contains(engine)
}

pub fn grant(paths: &Paths, repo: &str, engines: &[String]) -> Result<(), String> {
    let key = canonical(repo);
    if !crate::paths::is_safe_repository(&key) {
        return Err("仓库名必须是 owner/name".into());
    }
    let mut current = table(paths);
    let mut allowed = current.get(&key).cloned().unwrap_or_default();
    for engine in engines {
        if crate::engine::descriptor::catalog_ids().contains(&engine.as_str()) {
            allowed.insert(engine.clone());
        }
    }
    if allowed.is_empty() {
        current.remove(&key);
    } else {
        current.insert(key, allowed);
    }
    write_table(paths, &current)?;
    synchronize(paths);
    Ok(())
}

pub fn revoke(paths: &Paths, repo: &str, engine: &str) -> Result<(), String> {
    let mut current = table(paths);
    let key = canonical(repo);
    if let Some(allowed) = current.get_mut(&key) {
        allowed.remove(engine);
        if allowed.is_empty() {
            current.remove(&key);
        }
    }
    write_table(paths, &current)?;
    synchronize(paths);
    Ok(())
}

pub fn revoke_all(paths: &Paths, repo: &str) -> Result<(), String> {
    let mut current = table(paths);
    current.remove(&canonical(repo));
    write_table(paths, &current)?;
    synchronize(paths);
    Ok(())
}

/// Link path inside an engine's model root.
pub fn link_path(paths: &Paths, engine: &str, repo: &str, layout: ModelLayout) -> PathBuf {
    let root = paths.models_dir(engine);
    match layout {
        ModelLayout::Nested => root.join(canonical(repo)),
        ModelLayout::Flat | ModelLayout::External => root.join(folder(repo)),
    }
}

pub fn is_shared_link(path: &Path, shared_root: &Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !metadata.file_type().is_symlink() {
        return false;
    }
    let Ok(target) = std::fs::read_link(path) else {
        return false;
    };
    let absolute = if target.is_absolute() {
        target
    } else {
        path.parent().unwrap_or(shared_root).join(target)
    };
    paths::contains(&absolute, shared_root)
}

/// Make the links match the table. Only links whose target is inside the shared
/// root are touched; a user's own weights or symlink stay where they are.
pub fn synchronize(paths: &Paths) {
    let shared_root = paths.shared_models_dir();
    let table = table(paths);
    let packs = crate::engine::store::InstalledPacks::scan(paths);
    for id in crate::engine::descriptor::catalog_ids() {
        let layout = packs
            .latest(id)
            .map(|pack| pack.descriptor().model_layout)
            .unwrap_or_else(|| crate::engine::descriptor::descriptor(id).model_layout);
        let root = paths.models_dir(id);
        // Keyed by the shared path so stale links compare by target, and by
        // repo so link names never have to be recovered from the folder name.
        let allowed: BTreeMap<PathBuf, String> = table
            .iter()
            .filter(|(_, engines)| engines.contains(id))
            .map(|(repo, _)| (shared_path(paths, repo), repo.clone()))
            .filter(|(path, _)| path.is_dir())
            .collect();

        // Remove stale shared links.
        for link in links_under(&root, layout) {
            if !is_shared_link(&link, &shared_root) {
                continue;
            }
            let target = std::fs::read_link(&link).unwrap_or_default();
            let absolute = if target.is_absolute() {
                target
            } else {
                link.parent().unwrap_or(&root).join(target)
            };
            if !allowed.contains_key(&absolute) {
                let _ = std::fs::remove_file(&link);
            }
        }

        if id == "splash" {
            continue; // Splash uses --target, never a link.
        }
        for (shared, repo) in &allowed {
            let link = link_path(paths, id, repo, layout);
            if let Ok(target) = std::fs::read_link(&link) {
                if target == *shared {
                    continue;
                }
                let _ = std::fs::remove_file(&link);
            } else if link.exists() {
                // A real copy already lives here; do not replace the user's files.
                continue;
            }
            if let Some(parent) = link.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::create_dir_all(&root);
            let _ = std::os::unix::fs::symlink(shared, &link);
        }
    }
}

/// How deep a shared link may sit under an engine's model root. Nested engines
/// link `owner/repo`; the extra level also finds links left by earlier builds
/// that split every `--` in the folder name into another path component.
const MAX_LINK_DEPTH: usize = 2;

fn links_under(root: &Path, layout: ModelLayout) -> Vec<PathBuf> {
    let mut result = Vec::new();
    collect_links(root, layout == ModelLayout::Nested, 0, &mut result);
    result
}

fn collect_links(directory: &Path, nested: bool, depth: usize, result: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            result.push(path);
        } else if nested && depth < MAX_LINK_DEPTH && metadata.is_dir() {
            collect_links(&path, nested, depth + 1, result);
        }
    }
}

/// Shared rows visible to Splash (which has no link directory row).
pub fn rows_for(paths: &Paths, engine: &str) -> Vec<crate::models::ModelRow> {
    let table = table(paths);
    let mut rows = Vec::new();
    for (repo, engines) in table {
        if !engines.contains(engine) {
            continue;
        }
        let Some(model) = shared_model(paths, &repo) else {
            continue;
        };
        let target_name = model
            .target
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let path = model.path;
        let modified = std::fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs_f64())
            .unwrap_or_default();
        let base = repo.rsplit('/').next().unwrap_or(&repo);
        rows.push(crate::models::ModelRow {
            id: repo.clone(),
            engine: engine.to_string(),
            name: base.to_string(),
            path: path.display().to_string(),
            bytes: model.bytes,
            modified,
            quantization: crate::models::quant_token(&target_name)
                .or_else(|| crate::models::quant_token(base)),
            family: None,
            capabilities: crate::models::model_capabilities(&path, base),
            shared: true,
        });
    }
    rows
}

/// Remove one shared copy and every link that referred to it.
pub fn delete_shared(state: &Arc<AppState>, repo: &str) -> Result<(), String> {
    if !paths::is_safe_repository(&canonical(repo)) {
        return Err("共享目录里没有这个模型".into());
    }
    let path = shared_path(&state.paths, repo);
    if !paths::contains(&path, &state.paths.shared_models_dir()) || !path.exists() {
        return Err("共享目录里没有这个模型".into());
    }
    std::fs::remove_dir_all(&path).map_err(|error| error.to_string())?;
    revoke_all(&state.paths, repo)?;
    Ok(())
}

pub fn shared_summaries(paths: &Paths) -> Vec<(String, BTreeSet<String>, u64)> {
    table(paths)
        .into_iter()
        .filter_map(|(repo, engines)| {
            let model = shared_model(paths, &repo)?;
            Some((repo, engines, model.bytes))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalizes_flat_and_variant_ids() {
        assert_eq!(canonical("owner--repo"), "owner/repo");
        assert_eq!(canonical("owner/repo:Q4"), "owner/repo");
        assert_eq!(folder("owner/repo"), "owner--repo");
    }

    fn temp_paths() -> (PathBuf, Paths) {
        let root = std::env::temp_dir().join(format!("flashcat-share-{}", uuid::Uuid::new_v4()));
        let support = root.join("support");
        std::fs::create_dir_all(&support).unwrap();
        let paths = Paths {
            home: root.clone(),
            support,
            logs: root.join("logs"),
        };
        (root, paths)
    }

    fn create_shared(paths: &Paths, repo: &str) {
        let folder = shared_path(paths, repo);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("model.gguf"), b"weights").unwrap();
    }

    #[test]
    fn grants_links_for_flat_and_nested_but_not_splash() {
        let (root, paths) = temp_paths();
        create_shared(&paths, "owner/repo");
        grant(
            &paths,
            "owner/repo",
            &["omlx".into(), "mlx-serve".into(), "splash".into()],
        )
        .unwrap();

        let shared = shared_path(&paths, "owner/repo");
        let flat = link_path(&paths, "omlx", "owner/repo", ModelLayout::Flat);
        let nested = link_path(&paths, "mlx-serve", "owner/repo", ModelLayout::Nested);
        assert_eq!(std::fs::read_link(&flat).unwrap(), shared);
        assert_eq!(std::fs::read_link(&nested).unwrap(), shared);
        assert!(!link_path(&paths, "splash", "owner/repo", ModelLayout::Nested).exists());
        assert!(engines_for(&paths, "owner--repo").contains("splash"));
        assert!(is_shared_link(&flat, &paths.shared_models_dir()));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn revoke_removes_only_the_shared_link() {
        let (root, paths) = temp_paths();
        create_shared(&paths, "owner/repo");
        grant(&paths, "owner/repo", &["omlx".into(), "mlx-serve".into()]).unwrap();
        let flat = link_path(&paths, "omlx", "owner/repo", ModelLayout::Flat);
        let nested = link_path(&paths, "mlx-serve", "owner/repo", ModelLayout::Nested);

        revoke(&paths, "owner/repo", "omlx").unwrap();
        assert!(!flat.exists());
        assert!(nested.exists());
        assert!(shared_path(&paths, "owner/repo").is_dir());
        assert!(!engines_for(&paths, "owner/repo").contains("omlx"));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn synchronize_never_replaces_a_real_directory_or_a_foreign_link() {
        let (root, paths) = temp_paths();
        create_shared(&paths, "owner/repo");
        let flat = link_path(&paths, "omlx", "owner/repo", ModelLayout::Flat);
        std::fs::create_dir_all(&flat).unwrap();
        std::fs::write(flat.join("local.gguf"), b"local").unwrap();

        grant(&paths, "owner/repo", &["omlx".into()]).unwrap();
        assert!(flat.is_dir());
        assert!(!std::fs::symlink_metadata(&flat)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(flat.join("local.gguf").exists());

        // A user's own symlink pointing outside the shared folder is not ours to
        // remove, even when the repo is revoked.
        let foreign = paths.models_dir("omlx").join("mine");
        std::fs::create_dir_all(foreign.parent().unwrap()).unwrap();
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, &foreign).unwrap();
        revoke_all(&paths, "owner/repo").unwrap();
        assert!(std::fs::symlink_metadata(&foreign)
            .unwrap()
            .file_type()
            .is_symlink());

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn splash_lists_an_authorized_shared_copy_without_a_local_dir() {
        let (root, paths) = temp_paths();
        create_shared(&paths, "owner/repo");
        grant(&paths, "owner/repo", &["splash".into()]).unwrap();
        assert!(!paths.models_dir("splash").exists());

        let rows = crate::models::installed_models(&paths, "splash", ModelLayout::Nested);
        let row = rows.iter().find(|row| row.id == "owner/repo").unwrap();
        assert!(row.shared);
        assert_eq!(
            row.path,
            shared_path(&paths, "owner/repo").display().to_string()
        );

        revoke_all(&paths, "owner/repo").unwrap();
        let rows = crate::models::installed_models(&paths, "splash", ModelLayout::Nested);
        assert!(!rows.iter().any(|row| row.id == "owner/repo"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unsafe_ids_never_resolve_to_the_shared_root() {
        let (root, paths) = temp_paths();
        for repo in [".", "..", "../evil", "/"] {
            let path = shared_path(&paths, repo);
            assert_ne!(path, paths.shared_models_dir());
            assert!(path.starts_with(paths.shared_models_dir()));
            assert!(shared_model(&paths, repo).is_none());
            assert!(!is_shared(&paths, repo));
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn table_rejects_unsafe_repositories() {
        let (root, paths) = temp_paths();
        assert!(grant(&paths, "../../etc", &["omlx".into()]).is_err());
        assert!(table(&paths).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn shared_model_reads_gguf_and_draft() {
        let root = std::env::temp_dir().join(format!("flashcat-share-{}", uuid::Uuid::new_v4()));
        let support = root.join("support");
        let folder = support.join("shared-models/owner--repo");
        std::fs::create_dir_all(folder.join("draft")).unwrap();
        std::fs::write(folder.join("model.gguf"), b"x").unwrap();
        std::fs::write(folder.join("mmproj-model.gguf"), b"y").unwrap();
        std::fs::write(folder.join("draft/config.json"), b"{}").unwrap();
        std::fs::write(folder.join("draft/model.safetensors"), b"w").unwrap();
        let paths = Paths {
            home: root.clone(),
            support,
            logs: root.join("logs"),
        };
        let model = shared_model(&paths, "owner/repo").unwrap();
        assert!(model.target.ends_with("model.gguf"));
        assert!(model.draft.is_some());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn repo_names_with_double_dashes_link_and_clean_up_by_repo() {
        let (root, paths) = temp_paths();
        create_shared(&paths, "owner/my--repo");
        let shared = shared_path(&paths, "owner/my--repo");
        // A link left by the old folder-name round trip lands three levels deep.
        let stale = paths.models_dir("mlx-serve").join("owner/my/repo");
        std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&shared, &stale).unwrap();

        grant(&paths, "owner/my--repo", &["mlx-serve".into()]).unwrap();
        let link = link_path(&paths, "mlx-serve", "owner/my--repo", ModelLayout::Nested);
        assert_eq!(std::fs::read_link(&link).unwrap(), shared);

        revoke_all(&paths, "owner/my--repo").unwrap();
        assert!(std::fs::symlink_metadata(&link).is_err());
        assert!(std::fs::symlink_metadata(&stale).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
