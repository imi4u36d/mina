// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! MINA 私有的 omp 自动审批扩展安装与启动配置。
//!
//! 扩展默认使用当前 omp 会话模型作为分类器。所有文件都放在 MINA 的 support
//! 目录下，不修改 omp 的全局插件注册表或用户配置。
//! auto 启动还要求 omp 在 available_commands_update 中报告 auto-approval；
//! 未报告时拒绝启动，避免 yolo 退化为完全访问。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tokio::process::Command;
use tokio::time::timeout;

const AUTO_APPROVAL_PACKAGE: &str = "omp-auto-approval@0.1.0";
const INSTALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

#[derive(Debug, Clone)]
pub struct AutoApprovalLayout {
    pub extension: PathBuf,
    pub config: PathBuf,
    pub logs: PathBuf,
    pub overlay: PathBuf,
    plugin_home: PathBuf,
}

impl AutoApprovalLayout {
    fn new(support: &Path) -> Self {
        let plugin_home = support.join("omp-auto-approval-home");
        let root = support.join("auto-approval");
        Self {
            extension: plugin_home.join(".omp/plugins/node_modules/omp-auto-approval/index.ts"),
            config: root.join("config.json"),
            logs: root.join("logs"),
            overlay: root.join("overlay.json"),
            plugin_home,
        }
    }

    fn write_config(&self) -> Result<(), String> {
        std::fs::create_dir_all(&self.logs)
            .map_err(|error| format!("无法创建自动审批日志目录：{error}"))?;
        write_json(
            &self.config,
            json!({
                "enabled": true,
                // auto 是失败即拒绝； omp 自己明确要求人工审批的请求仍由 MINA 弹窗。
                "mode": "auto",
                "classifierModel": null,
                "audit": true,
            }),
        )?;
        // JSON 是 YAML 的子集，omp 的 --config 也接受它；避免路径转义问题。
        write_json(
            &self.overlay,
            json!({ "extensions": [self.extension.to_string_lossy()] }),
        )?;
        Ok(())
    }
}

fn write_json(path: &Path, value: Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("无法创建自动审批配置目录：{error}"))?;
    }
    let temporary = path.with_extension("tmp");
    let mut bytes = serde_json::to_vec_pretty(&value).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    std::fs::write(&temporary, bytes).map_err(|error| format!("无法写入自动审批配置：{error}"))?;
    std::fs::rename(&temporary, path).map_err(|error| format!("无法保存自动审批配置：{error}"))
}

/// 确保扩展已安装，并生成只供当前 omp 进程使用的配置。
pub async fn ensure(binary: &Path, support: &Path) -> Result<AutoApprovalLayout, String> {
    ensure_with_timeout(binary, support, INSTALL_TIMEOUT).await
}

async fn ensure_with_timeout(
    binary: &Path,
    support: &Path,
    install_timeout: std::time::Duration,
) -> Result<AutoApprovalLayout, String> {
    let layout = AutoApprovalLayout::new(support);
    std::fs::create_dir_all(support).map_err(|error| format!("无法创建 MINA 支持目录：{error}"))?;

    if !layout.extension.is_file() {
        std::fs::create_dir_all(&layout.plugin_home)
            .map_err(|error| format!("无法创建自动审批扩展目录：{error}"))?;
        let output = timeout(
            install_timeout,
            Command::new(binary)
                .arg("plugin")
                .arg("install")
                .arg(AUTO_APPROVAL_PACKAGE)
                .args(["--scope", "user", "--json"])
                .env("HOME", &layout.plugin_home)
                .current_dir(support)
                .kill_on_drop(true)
                .output(),
        )
        .await
        .map_err(|_| format!("安装 {AUTO_APPROVAL_PACKAGE} 超时"))?
        .map_err(|error| format!("无法运行 omp 插件安装器：{error}"))?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            let detail = detail.trim();
            let detail = detail.chars().take(1200).collect::<String>();
            return Err(if detail.is_empty() {
                format!("安装 {AUTO_APPROVAL_PACKAGE} 失败")
            } else {
                format!("安装 {AUTO_APPROVAL_PACKAGE} 失败：{detail}")
            });
        }
    }

    if !layout.extension.is_file() {
        return Err(format!(
            "omp 自动审批扩展安装后未找到 {}: 请检查 MINA 私有插件目录",
            layout.extension.display()
        ));
    }
    layout.write_config()?;
    Ok(layout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mina-auto-approval-test-{name}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_script(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(path, permissions).unwrap();
    }

    #[tokio::test]
    async fn existing_extension_uses_private_current_model_config() {
        let root = temp_dir("config");
        let layout = AutoApprovalLayout::new(&root);
        std::fs::create_dir_all(layout.extension.parent().unwrap()).unwrap();
        std::fs::write(&layout.extension, "export default function () {}\n").unwrap();

        let prepared = ensure(Path::new("/not-used-by-this-test"), &root)
            .await
            .unwrap();
        let config: Value =
            serde_json::from_slice(&std::fs::read(&prepared.config).unwrap()).unwrap();
        assert_eq!(config["enabled"], true);
        assert_eq!(config["mode"], "auto");
        assert!(config["classifierModel"].is_null());
        let overlay: Value =
            serde_json::from_slice(&std::fs::read(&prepared.overlay).unwrap()).unwrap();
        assert_eq!(
            overlay["extensions"][0].as_str(),
            Some(prepared.extension.to_string_lossy().as_ref())
        );
        assert!(prepared.logs.is_dir());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn install_success_uses_private_home_and_arguments() {
        let root = temp_dir("install-success");
        let script = root.join("omp-stub");
        write_script(
            &script,
            r#"printf '%s\n' "$HOME" > "$HOME/install.home"
printf '%s\n' "$*" > "$HOME/install.args"
printf '%s\n' "$PWD" > "$HOME/install.cwd"
mkdir -p "$HOME/.omp/plugins/node_modules/omp-auto-approval"
printf 'export default function () {}\n' > "$HOME/.omp/plugins/node_modules/omp-auto-approval/index.ts""#,
        );

        let prepared = ensure_with_timeout(&script, &root, std::time::Duration::from_secs(1))
            .await
            .unwrap();
        let home = root.join("omp-auto-approval-home");
        assert_eq!(
            std::fs::canonicalize(
                std::fs::read_to_string(home.join("install.home"))
                    .unwrap()
                    .trim()
            )
            .unwrap(),
            std::fs::canonicalize(&home).unwrap()
        );
        assert_eq!(
            std::fs::read_to_string(home.join("install.args"))
                .unwrap()
                .trim(),
            "plugin install omp-auto-approval@0.1.0 --scope user --json"
        );
        assert_eq!(
            std::fs::canonicalize(
                std::fs::read_to_string(home.join("install.cwd"))
                    .unwrap()
                    .trim()
            )
            .unwrap(),
            std::fs::canonicalize(&root).unwrap()
        );
        assert!(prepared.extension.is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn install_failure_reports_bounded_stderr() {
        let root = temp_dir("install-failure");
        let script = root.join("omp-stub");
        write_script(
            &script,
            r#"printf 'installer failed\n' >&2
head -c 1500 /dev/zero | tr '\0' 'x' >&2
exit 7"#,
        );

        let error = ensure_with_timeout(&script, &root, std::time::Duration::from_secs(1))
            .await
            .unwrap_err();
        assert!(error.contains("installer failed"));
        let prefix = format!("安装 {AUTO_APPROVAL_PACKAGE} 失败：")
            .chars()
            .count();
        assert!(error.chars().count() <= prefix + 1200);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn install_timeout_is_bounded() {
        let root = temp_dir("install-timeout");
        let script = root.join("omp-stub");
        write_script(&script, "exec sleep 5");

        let error = ensure_with_timeout(&script, &root, std::time::Duration::from_millis(50))
            .await
            .unwrap_err();
        assert!(error.contains("超时"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
