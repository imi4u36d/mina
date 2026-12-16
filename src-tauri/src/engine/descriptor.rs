// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use serde::{Deserialize, Serialize};

/// A compiled lifecycle adapter. Unknown adapters fall back to `standard`, so a
/// newer pack is still decodable by this build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Adapter {
    Standard,
    Splash,
    Omlx,
    Mtplx,
    MlxServe,
}

impl Adapter {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "splash" => Self::Splash,
            "omlx" => Self::Omlx,
            "mtplx" => Self::Mtplx,
            "mlx-serve" | "mlxserve" => Self::MlxServe,
            _ => Self::Standard,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelLayout {
    Flat,
    Nested,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SwitchMode {
    Hot,
    Restart,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelAction {
    pub method: String,
    pub path: String,
    pub body: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelControl {
    pub load: Option<ModelAction>,
    pub unload: Option<ModelAction>,
    pub rescan: Option<ModelAction>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineDescriptor {
    pub id: String,
    pub display_name: String,
    pub summary: String,
    pub accent: String,
    pub adapter: Adapter,
    pub default_port: u16,
    pub min_macos: String,
    pub port_range_size: usize,
    pub startup_timeout: f64,
    pub switch_mode: SwitchMode,
    pub capabilities: Vec<String>,
    pub model_layout: ModelLayout,
    pub model_control: Option<ModelControl>,
    pub license: Option<String>,
    pub upstream_repository: Option<String>,
}

impl EngineDescriptor {
    pub fn requires_model(&self) -> bool {
        self.model_layout != ModelLayout::Flat
            || matches!(self.adapter, Adapter::Splash | Adapter::Mtplx)
    }

    pub fn is_hot(&self) -> bool {
        self.switch_mode == SwitchMode::Hot
    }
}

fn caps(list: &[&str]) -> Vec<String> {
    list.iter().map(|item| item.to_string()).collect()
}

fn hot_control() -> Option<ModelControl> {
    None
}

/// The explicit engine set. Adding an engine is a source change here; packs are
/// discovered at runtime but never invent new engines.
pub fn catalog() -> Vec<EngineDescriptor> {
    vec![
        EngineDescriptor {
            id: "splash".into(),
            display_name: "Splash".into(),
            summary: "单模型 GGUF 运行时，专注 DFlash2 投机解码与视觉。".into(),
            accent: "#D26A20".into(),
            adapter: Adapter::Splash,
            default_port: 8000,
            min_macos: "26.0".into(),
            port_range_size: 20,
            startup_timeout: 660.0,
            switch_mode: SwitchMode::Restart,
            capabilities: caps(&[
                "chat",
                "streaming",
                "vision",
                "reasoning",
                "single-model",
                "draft",
                "tool-use",
            ]),
            model_layout: ModelLayout::Nested,
            model_control: hot_control(),
            license: Some("Proprietary".into()),
            upstream_repository: Some("incoai/splash".into()),
        },
        EngineDescriptor {
            id: "omlx".into(),
            display_name: "oMLX".into(),
            summary: "通用 MLX 引擎，多模型热切换，MTP / DFlash2 按模型配置。".into(),
            accent: "#177F86".into(),
            adapter: Adapter::Omlx,
            default_port: 8100,
            min_macos: "15.0".into(),
            port_range_size: 20,
            startup_timeout: 180.0,
            switch_mode: SwitchMode::Hot,
            capabilities: caps(&[
                "chat",
                "streaming",
                "vision",
                "reasoning",
                "multi-model",
                "hot-load",
                "hot-unload",
                "model-rescan",
            ]),
            model_layout: ModelLayout::Flat,
            model_control: Some(ModelControl {
                load: Some(ModelAction {
                    method: "POST".into(),
                    path: "/v1/models/{model}/load".into(),
                    body: None,
                }),
                unload: Some(ModelAction {
                    method: "POST".into(),
                    path: "/v1/models/{model}/unload".into(),
                    body: None,
                }),
                rescan: Some(ModelAction {
                    method: "POST".into(),
                    path: "/v1/models/rescan".into(),
                    body: None,
                }),
            }),
            license: Some("Apache-2.0".into()),
            upstream_repository: Some("jundot/omlx".into()),
        },
        EngineDescriptor {
            id: "mtplx".into(),
            display_name: "MTPLX".into(),
            summary: "专注 Qwen MTP 投机解码的单模型运行时。".into(),
            accent: "#5B57C9".into(),
            adapter: Adapter::Mtplx,
            default_port: 8200,
            min_macos: "26.0".into(),
            port_range_size: 20,
            startup_timeout: 300.0,
            switch_mode: SwitchMode::Restart,
            capabilities: caps(&[
                "chat",
                "streaming",
                "vision",
                "reasoning",
                "single-model",
                "mtp",
                "serial",
            ]),
            model_layout: ModelLayout::Flat,
            model_control: hot_control(),
            license: Some("Apache-2.0".into()),
            upstream_repository: Some("youssofal/mtplx".into()),
        },
        EngineDescriptor {
            id: "mlx-serve".into(),
            display_name: "MLX-Serve".into(),
            summary: "原生 MLX / GGUF 通用引擎，多模型热加载，无需 Python。".into(),
            accent: "#0A84FF".into(),
            adapter: Adapter::MlxServe,
            default_port: 8300,
            min_macos: "26.4".into(),
            port_range_size: 20,
            startup_timeout: 600.0,
            switch_mode: SwitchMode::Hot,
            capabilities: caps(&[
                "chat",
                "streaming",
                "vision",
                "reasoning",
                "image",
                "speech",
                "multi-model",
                "hot-load",
                "hot-unload",
                "model-rescan",
                "tool-use",
            ]),
            model_layout: ModelLayout::Nested,
            model_control: Some(ModelControl {
                load: Some(ModelAction {
                    method: "POST".into(),
                    path: "/v1/load-model".into(),
                    body: Some(serde_json::json!({"model": "{model}", "default": true})),
                }),
                unload: Some(ModelAction {
                    method: "POST".into(),
                    path: "/v1/unload-model".into(),
                    body: Some(serde_json::json!({"model": "{model}"})),
                }),
                rescan: Some(ModelAction {
                    method: "POST".into(),
                    path: "/v1/models/rescan".into(),
                    body: None,
                }),
            }),
            license: Some("MIT".into()),
            upstream_repository: Some("ddalcu/mlx-serve".into()),
        },
    ]
}

pub fn catalog_ids() -> Vec<&'static str> {
    vec!["splash", "omlx", "mtplx", "mlx-serve"]
}

pub fn descriptor(id: &str) -> EngineDescriptor {
    catalog()
        .into_iter()
        .find(|item| item.id == id)
        .unwrap_or_else(|| EngineDescriptor {
            id: id.to_string(),
            display_name: id.replace('-', " "),
            summary: "通过运行时 pack 接入的引擎。".into(),
            accent: "#8E8E93".into(),
            adapter: Adapter::Standard,
            default_port: 8500,
            min_macos: "14.0".into(),
            port_range_size: 20,
            startup_timeout: 300.0,
            switch_mode: SwitchMode::Restart,
            capabilities: caps(&["chat", "streaming", "single-model"]),
            model_layout: ModelLayout::Flat,
            model_control: None,
            license: None,
            upstream_repository: None,
        })
}
