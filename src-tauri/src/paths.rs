// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! One source of truth for every path the app, the CLI and the gateway use.

use std::path::{Path, PathBuf};

/// Folder name under `~/Library/`. Every other on-disk name hangs off this.
const APP_DIR: &str = "MINA";

#[derive(Debug, Clone)]
pub struct Paths {
    pub home: PathBuf,
    pub support: PathBuf,
    pub logs: PathBuf,
}

impl Paths {
    pub fn discover() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let support = env_path("MINA_SUPPORT_DIR")
            .unwrap_or_else(|| home.join("Library/Application Support").join(APP_DIR));
        let logs =
            env_path("MINA_LOGS_DIR").unwrap_or_else(|| home.join("Library/Logs").join(APP_DIR));
        Self {
            home,
            support,
            logs,
        }
    }

    pub fn engines_dir(&self) -> PathBuf {
        self.support.join("engines")
    }

    pub fn models_root(&self) -> PathBuf {
        self.support.join("models")
    }

    /// One copy of the weights, shared by the engines listed in
    /// `model-shares.json`. Deliberately outside `models/`: anything at the
    /// root's first two levels is scanned as an engine model, and a
    /// `shared-models` owner row would be junk.
    pub fn shared_models_dir(&self) -> PathBuf {
        self.support.join("shared-models")
    }

    pub fn model_shares_file(&self) -> PathBuf {
        self.support.join("model-shares.json")
    }

    pub fn models_dir(&self, id: &str) -> PathBuf {
        self.models_root().join(id)
    }

    /// A released Splash pack is `PACKAGED`: its writable data lives under
    /// `~/Library/Application Support/Splash`, not under MINA's own model
    /// root. The native app reads the same location, so a model downloaded in
    /// either build stays visible.
    pub fn splash_models_dir(&self) -> PathBuf {
        self.home.join("Library/Application Support/Splash/models")
    }

    pub fn engine_models_dir(&self, id: &str) -> PathBuf {
        if id != "splash" {
            return self.models_dir(id);
        }
        // The durable Splash assembly lives in MINA's model root; a pack
        // that was migrated can also expose its own data root. Prefer the one
        // that actually contains a resolved assembly.
        let local = self.models_dir(id);
        if local.join(".resolved").exists() || local.join(".selections").exists() {
            local
        } else if self.splash_models_dir().exists() {
            self.splash_models_dir()
        } else {
            local
        }
    }

    pub fn engine_config_file(&self) -> PathBuf {
        self.support.join("engines.json")
    }

    pub fn history_file(&self) -> PathBuf {
        self.support.join("chat-history.json")
    }

    pub fn conversation_file(&self) -> PathBuf {
        self.support.join("conversation.json")
    }

    pub fn workspaces_file(&self) -> PathBuf {
        self.support.join("workspaces.json")
    }

    pub fn settings_file(&self) -> PathBuf {
        self.support.join("desktop-settings.json")
    }

    pub fn personas_file(&self) -> PathBuf {
        self.support.join("personas.json")
    }

    pub fn voices_file(&self) -> PathBuf {
        self.support.join("voices.json")
    }

    pub fn download_tasks_file(&self) -> PathBuf {
        self.support.join("model-downloads.json")
    }

    /// Last known upstream releases for each engine; lets the engine page show
    /// update badges immediately on the next launch instead of probing GitHub.
    pub fn upstream_cache_file(&self) -> PathBuf {
        self.support.join("upstream-cache.json")
    }

    pub fn control_file(&self) -> PathBuf {
        self.support.join("control.json")
    }

    pub fn log_file(&self, engine: &str) -> PathBuf {
        self.logs.join(format!("{engine}.log"))
    }

    pub fn pid_file(&self, engine: &str) -> PathBuf {
        self.support.join(format!("{engine}.pid"))
    }

    pub fn pasted_images_dir(&self) -> PathBuf {
        self.support.join("pasted-images")
    }

    /// 拖放进来的文本/代码附件落盘处：webview 拿不到拖放文件路径，
    /// 截断后的正文写进支持目录，发送时与其他附件走同一条读取路径。
    pub fn pasted_files_dir(&self) -> PathBuf {
        self.support.join("pasted-files")
    }

    /// 拖放进来的非图片文件落盘处：DOM File 没有路径，字节回传后只能复制进
    /// 支持目录再引用，原文件移动或删除不影响已写入的引用。
    pub fn dropped_files_dir(&self) -> PathBuf {
        self.support.join("dropped-files")
    }

    pub fn identity_images_dir(&self) -> PathBuf {
        self.support.join("identity-images")
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        for dir in [
            &self.support,
            &self.logs,
            &self.engines_dir(),
            &self.models_root(),
            &self.shared_models_dir(),
            &self.pasted_images_dir(),
            &self.pasted_files_dir(),
            &self.dropped_files_dir(),
            &self.identity_images_dir(),
        ] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Reads `MINA_<suffix>`; one place decides the prefix every override shares.
pub fn env_var(suffix: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(format!("MINA_{}", suffix.to_ascii_uppercase()))
        .filter(|value| !value.is_empty())
}

/// Same lookup with a lossy `String`, for endpoints and tokens.
pub fn env_var_string(suffix: &str) -> Option<String> {
    env_var(suffix).map(|value| value.to_string_lossy().into_owned())
}

/// `repo` may arrive as `owner/name:variant`; only the repository part takes
/// part in path decisions.
pub fn repository_base(model: &str) -> &str {
    model.split(':').next().unwrap_or(model)
}

pub fn is_safe_repository(model: &str) -> bool {
    let base = repository_base(model);
    let mut parts = base.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !owner.is_empty()
        && !name.is_empty()
        && owner
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !base.contains("..")
}

/// Flat weights directory name: `owner--repo`, the id every flat engine serves.
pub fn model_folder_name(repo: &str) -> String {
    repo.replace('/', "--").replace(':', "-")
}

pub fn contains(path: &Path, root: &Path) -> bool {
    let path = normalize(path);
    let root = normalize(root);
    path == root || path.starts_with(&root)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_flat_and_stable() {
        assert_eq!(
            model_folder_name("mlx-community/Qwen3.8-27B-4bit"),
            "mlx-community--Qwen3.8-27B-4bit"
        );
        assert_eq!(
            model_folder_name("unsloth/Inkling-2-Mini-GGUF:UD-Q4_K_M"),
            "unsloth--Inkling-2-Mini-GGUF-UD-Q4_K_M"
        );
    }

    #[test]
    fn repository_ids_are_fenced() {
        assert!(is_safe_repository("owner/name"));
        assert!(!is_safe_repository("../../etc"));
        assert!(!is_safe_repository("owner"));
        assert!(!is_safe_repository("owner/name/extra"));
        assert!(!is_safe_repository("owner/na me"));
    }
}
