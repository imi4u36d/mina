// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::path::PathBuf;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::logs::now_seconds;
use crate::paths::Paths;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Workspace {
    pub path: String,
    pub name: String,
    pub sort_index: u32,
    pub pinned_at: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Snapshot {
    version: Option<u32>,
    root_path: Option<String>,
    workspaces: Option<Vec<Workspace>>,
}

pub struct WorkspaceStore {
    path: PathBuf,
    workspaces: Mutex<Vec<Workspace>>,
}

impl WorkspaceStore {
    pub fn load(paths: &Paths) -> Self {
        let path = paths.workspaces_file();
        let snapshot = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Snapshot>(&text).ok())
            .unwrap_or_default();
        let mut workspaces = snapshot.workspaces.unwrap_or_default();
        if snapshot.version.unwrap_or(1) < 2 {
            if let Some(root) = snapshot
                .root_path
                .filter(|root| std::path::Path::new(root).is_dir())
            {
                workspaces = vec![Workspace {
                    path: root.clone(),
                    name: std::path::Path::new(&root)
                        .file_name()
                        .map(|value| value.to_string_lossy().to_string())
                        .unwrap_or_else(|| root.clone()),
                    sort_index: 0,
                    pinned_at: None,
                }];
            }
        }
        workspaces.retain(|workspace| std::path::Path::new(&workspace.path).is_dir());
        workspaces.sort_by_key(|workspace| workspace.sort_index);
        for (index, workspace) in workspaces.iter_mut().enumerate() {
            workspace.sort_index = index as u32;
        }
        Self {
            path,
            workspaces: Mutex::new(workspaces),
        }
    }

    pub fn list(&self) -> Vec<Workspace> {
        self.workspaces.lock().clone()
    }

    pub fn add(&self, path: &str) -> Result<Workspace, String> {
        let path = std::path::Path::new(path)
            .canonicalize()
            .map_err(|error| error.to_string())?;
        if !path.is_dir() {
            return Err("工作目录不存在".into());
        }
        let display = path.display().to_string();
        let mut workspaces = self.workspaces.lock();
        if let Some(existing) = workspaces
            .iter()
            .find(|workspace| workspace.path == display)
        {
            return Ok(existing.clone());
        }
        let workspace = Workspace {
            name: path
                .file_name()
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_else(|| display.clone()),
            path: display,
            sort_index: workspaces.len() as u32,
            pinned_at: None,
        };
        workspaces.push(workspace.clone());
        drop(workspaces);
        self.save();
        Ok(workspace)
    }

    pub fn remove(&self, id: &str) {
        let mut workspaces = self.workspaces.lock();
        workspaces.retain(|workspace| workspace.path != id);
        for (index, workspace) in workspaces.iter_mut().enumerate() {
            workspace.sort_index = index as u32;
        }
        drop(workspaces);
        self.save();
    }

    pub fn set_pinned(&self, id: &str, pinned: bool) {
        let mut workspaces = self.workspaces.lock();
        if let Some(workspace) = workspaces.iter_mut().find(|workspace| workspace.path == id) {
            workspace.pinned_at = if pinned { Some(now_seconds()) } else { None };
        }
        drop(workspaces);
        self.save();
    }

    fn save(&self) {
        let snapshot = Snapshot {
            version: Some(2),
            root_path: None,
            workspaces: Some(self.workspaces.lock().clone()),
        };
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string(&snapshot) {
            let _ = std::fs::write(&self.path, text);
        }
    }
}
