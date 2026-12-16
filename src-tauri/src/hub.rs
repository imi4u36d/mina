// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Hugging Face model discovery for the model square. The app only lists what
//! the Hub reports; ownership/format decisions stay here so the UI never
//! guesses "this looks like GGUF" from a name alone.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::state::AppState;

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HubItem {
    pub id: String,
    pub downloads: u64,
    pub likes: u64,
    pub last_modified: Option<String>,
    pub pipeline_tag: Option<String>,
    pub library: Option<String>,
    pub tags: Vec<String>,
    pub format: String,
    /// `model` for a launchable checkpoint, `draft` for a DFlash2 draft head.
    /// Draft heads have no GGUF/MLX format of their own but are still useful
    /// to Splash, so they survive the format filter in `search`.
    pub kind: String,
    pub gated: bool,
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubPage {
    pub items: Vec<HubItem>,
    pub page: u32,
    pub has_more: bool,
    pub source: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubFile {
    pub name: String,
    pub bytes: u64,
    pub lfs: bool,
    /// Content SHA-256 the source publishes for this file, when it has one.
    /// The downloader verifies the written bytes against it and compares it
    /// with the previous download so an update transfers only changed files.
    #[serde(skip_serializing)]
    pub sha256: Option<String>,
    /// An opaque change token for files whose source publishes no content
    /// hash (Hugging Face files stored in git). Two different tokens mean the
    /// file changed; it is never used as a local checksum.
    #[serde(skip_serializing)]
    pub etag: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubVariant {
    pub id: String,
    pub label: String,
    pub bytes: u64,
    /// Shards present in the repository for this build.
    pub parts: u32,
    /// Shards the build's naming declares but the repository does not publish
    /// at the target (an n-gram table stored once in a companion folder).
    pub missing_parts: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubCompanionOption {
    pub id: String,
    pub label: String,
    pub bytes: u64,
    pub recommended: bool,
    /// Carried through to the download plan so a companion shard is verified
    /// and matched across updates like any other file.
    #[serde(skip_serializing)]
    pub sha256: Option<String>,
    #[serde(skip_serializing)]
    pub etag: Option<String>,
}

/// Files a build needs but that are published once for every build, such as
/// the n-gram table of split GGUFs. The UI picks one option; the downloader
/// places it at the shard name the build expects.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubCompanion {
    pub kind: String,
    pub label: String,
    pub required: bool,
    pub options: Vec<HubCompanionOption>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubRepo {
    pub id: String,
    pub format: String,
    /// See `HubItem::kind`.
    pub kind: String,
    pub size: u64,
    pub files: Vec<HubFile>,
    pub variants: Vec<HubVariant>,
    pub companions: Vec<HubCompanion>,
    pub requires_variant: bool,
    pub gated: bool,
    pub tags: Vec<String>,
    pub library: Option<String>,
    pub suggested_engines: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawSibling {
    #[serde(default)]
    rfilename: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    lfs: Option<RawLfs>,
    #[serde(default, rename = "blobId")]
    blob_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawLfs {
    #[serde(default)]
    size: u64,
    #[serde(default)]
    sha256: Option<String>,
    /// The tree API names the LFS digest `oid`; the model API names it
    /// `sha256`. Accept either spelling.
    #[serde(default)]
    oid: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawModel {
    #[serde(default)]
    id: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    likes: u64,
    #[serde(default, rename = "lastModified")]
    last_modified: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    pipeline_tag: Option<String>,
    #[serde(default)]
    library_name: Option<String>,
    #[serde(default)]
    gated: Value,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    siblings: Vec<RawSibling>,
}

pub async fn search(
    state: &Arc<AppState>,
    query: &str,
    sort: &str,
    format: &str,
    page: u32,
    source: &str,
) -> HubPage {
    let source = normalized_source(source);
    if source == "modelScope" {
        let endpoint = model_scope_endpoint();
        // 空查询 + 全部格式时按热门 GGUF / MLX 起一页：ModelScope 的热榜
        // 全是 safetensors，直接列出来会被格式过滤清空。
        if query.trim().is_empty() && format.is_empty() {
            return model_scope_browse(&state.http, &endpoint, sort).await;
        }
        return model_scope_search(&state.http, &endpoint, query, sort, format, page).await;
    }
    let source_label = match source {
        "hfMirror" => "HF-Mirror".to_string(),
        _ => "Hugging Face".to_string(),
    };
    let base = match source {
        "hfMirror" => "https://hf-mirror.com".to_string(),
        _ => state.settings.read().value.hf_base().to_string(),
    };
    let token = state.settings.read().value.hf_token.clone();
    if query.trim().is_empty() && format.is_empty() {
        return hugging_face_browse(&state.http, &base, &token, sort, &source_label).await;
    }
    hugging_face_search(
        &state.http,
        &base,
        &token,
        query,
        sort,
        format,
        page,
        &source_label,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn hugging_face_search(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    query: &str,
    sort: &str,
    format: &str,
    page: u32,
    source_label: &str,
) -> HubPage {
    let sort_key = match sort {
        "likes" => "likes",
        "modified" => "lastModified",
        _ => "downloads",
    };
    let mut request = client.get(format!("{base}/api/models")).query(&[
        ("search", query.trim().to_string()),
        ("sort", sort_key.to_string()),
        ("direction", "-1".to_string()),
        ("limit", "20".to_string()),
        ("skip", (page * 20).to_string()),
        ("full", "true".to_string()),
    ]);
    if format == "gguf" || format == "mlx" || format == "draft" {
        // HF's `filter` matches repository tags. `draft-model` is the tag the
        // released DFlash2 heads carry; their weight format can be either
        // safetensors or GGUF, so it is a role filter rather than a format one.
        let filter = if format == "draft" {
            "draft-model".to_string()
        } else {
            format.to_string()
        };
        request = request.query(&[("filter", filter)]);
    }
    if !token.is_empty() {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let response = request
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await;
    let response = match response {
        Ok(response) => response,
        Err(error) => {
            return HubPage {
                items: Vec::new(),
                page,
                has_more: false,
                source: source_label.to_string(),
                error: Some(format!("搜索失败：{error}")),
            }
        }
    };
    if !response.status().is_success() {
        return HubPage {
            items: Vec::new(),
            page,
            has_more: false,
            source: source_label.to_string(),
            error: Some(format!("搜索失败：HTTP {}", response.status().as_u16())),
        };
    }
    let raw: Vec<RawModel> = match response.json().await {
        Ok(rows) => rows,
        Err(error) => {
            return HubPage {
                items: Vec::new(),
                page,
                has_more: false,
                source: source_label.to_string(),
                error: Some(format!("搜索响应无效：{error}")),
            }
        }
    };
    let mut items: Vec<HubItem> = raw
        .into_iter()
        .filter(|row| !row.private)
        .filter(|row| {
            let format = detect_format(&row.tags, row.library_name.as_deref(), &row.id);
            format != "unknown" || repository_kind(&row.tags, &row.id) == "draft"
        })
        .map(|row| {
            let format = detect_format(&row.tags, row.library_name.as_deref(), &row.id);
            let kind = repository_kind(&row.tags, &row.id);
            let bytes: u64 = row
                .siblings
                .iter()
                .map(|file| {
                    file.size
                        .max(file.lfs.as_ref().map(|lfs| lfs.size).unwrap_or(0))
                })
                .sum();
            HubItem {
                id: row.id,
                downloads: row.downloads,
                likes: row.likes,
                last_modified: row.last_modified,
                pipeline_tag: row.pipeline_tag,
                library: row.library_name,
                tags: row.tags,
                format,
                kind: kind.into(),
                gated: gated(&row.gated),
                bytes: (bytes > 0).then_some(bytes),
            }
        })
        .collect();
    if format == "draft" {
        items.retain(|item| item.kind == "draft");
    }
    let has_more = items.len() >= 20;
    HubPage {
        items,
        page,
        has_more,
        source: source_label.to_string(),
        error: None,
    }
}

/// 空查询时的默认首页：热门 GGUF 与 MLX 各取一页再合并。榜单接口不认
/// 「两种格式都行」的过滤，只查一次再按格式过滤会一行不剩。
async fn hugging_face_browse(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    sort: &str,
    source_label: &str,
) -> HubPage {
    let (gguf, mlx) = tokio::join!(
        hugging_face_search(client, base, token, "", sort, "gguf", 0, source_label),
        hugging_face_search(client, base, token, "", sort, "mlx", 0, source_label)
    );
    merge_browse(vec![gguf, mlx], sort, source_label)
}

async fn model_scope_browse(client: &reqwest::Client, endpoint: &str, sort: &str) -> HubPage {
    let (gguf, mlx) = tokio::join!(
        model_scope_search(client, endpoint, "", sort, "gguf", 0),
        model_scope_search(client, endpoint, "", sort, "mlx", 0)
    );
    merge_browse(vec![gguf, mlx], sort, "ModelScope")
}

/// 合并两路默认浏览结果。默认首页不翻页，所以直接把两页（最多 40 条）都
/// 交给前端；`has_more` 固定为 false，避免合并后按单路页码翻页出现漏项。
fn merge_browse(pages: Vec<HubPage>, sort: &str, source_label: &str) -> HubPage {
    let mut error = None;
    let mut items: Vec<HubItem> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for page in pages {
        if error.is_none() {
            error = page.error;
        }
        for item in page.items {
            if seen.insert(item.id.clone()) {
                items.push(item);
            }
        }
    }
    sort_hub_items(&mut items, sort);
    let empty = items.is_empty();
    HubPage {
        items,
        page: 0,
        has_more: false,
        source: source_label.to_string(),
        error: if empty { error } else { None },
    }
}

fn sort_hub_items(items: &mut [HubItem], sort: &str) {
    match sort {
        "likes" => items.sort_by_key(|item| std::cmp::Reverse(item.likes)),
        "modified" => items.sort_by_key(|item| std::cmp::Reverse(item.last_modified.clone())),
        _ => items.sort_by_key(|item| std::cmp::Reverse(item.downloads)),
    }
}

fn base_name(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// The naming of a split GGUF part, `NAME-00001-of-00002.gguf`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SplitPart {
    pub number: u32,
    pub count: u32,
    /// Where the `-0000K-of-0000N.gguf` suffix starts in the full path.
    pub start: usize,
}

pub(crate) fn split_part(name: &str) -> Option<SplitPart> {
    let start = name.rfind('/').map(|index| index + 1).unwrap_or(0);
    let base = &name[start..];
    let lower = base.to_ascii_lowercase();
    if !lower.ends_with(".gguf") {
        return None;
    }
    let stem = &base[..base.len() - ".gguf".len()];
    let of = stem.rfind("-of-")?;
    let before = &stem[..of];
    let dash = before.rfind('-')?;
    let number = before[dash + 1..].parse::<u32>().ok()?;
    let count = stem[of + "-of-".len()..].parse::<u32>().ok()?;
    if number == 0 || count < number {
        return None;
    }
    Some(SplitPart {
        number,
        count,
        start: start + dash,
    })
}

pub(crate) fn is_projector(name: &str) -> bool {
    let base = base_name(name).to_ascii_lowercase();
    base.contains("mmproj") || base.contains("projector")
}

pub(crate) fn is_ngram_file(name: &str) -> bool {
    let base = base_name(name).to_ascii_lowercase();
    base.ends_with(".gguf") && (base.contains("ngram") || base.contains("n-gram"))
}

/// A GGUF published beside a model rather than as one: an MTP head, an
/// importance matrix, or a shared n-gram table. None of them is a variant.
fn is_companion_file(name: &str) -> bool {
    let base = base_name(name).to_ascii_lowercase();
    base.starts_with("mtp-") || base.starts_with("imatrix") || is_ngram_file(name)
}

/// One downloadable GGUF build: a whole file, the parts of a split GGUF at
/// the repository root, or the parts in a folder named after the variant.
#[derive(Debug, Clone)]
pub(crate) struct GgufTarget {
    pub name: String,
    pub files: Vec<String>,
    pub expected_parts: u32,
}

impl GgufTarget {
    pub fn missing_parts(&self) -> u32 {
        self.expected_parts.saturating_sub(self.files.len() as u32)
    }
}

/// Groups a repository's GGUF files into the builds a user picks from. The
/// Hub publishes the n-gram table of a split build once, outside the build's
/// folder, so it is a companion rather than a variant of its own.
pub(crate) fn gguf_targets(files: &[HubFile]) -> Vec<GgufTarget> {
    let whole: std::collections::BTreeSet<String> = files
        .iter()
        .filter_map(|file| {
            let lower = file.name.to_ascii_lowercase();
            if !lower.ends_with(".gguf")
                || file.name.contains('/')
                || split_part(&file.name).is_some()
                || is_projector(&file.name)
                || is_companion_file(&file.name)
            {
                return None;
            }
            Some(file.name[..file.name.len() - ".gguf".len()].to_string())
        })
        .collect();
    let mut targets: std::collections::BTreeMap<String, GgufTarget> = Default::default();
    for file in files {
        let lower = file.name.to_ascii_lowercase();
        if !lower.ends_with(".gguf") || is_projector(&file.name) || is_companion_file(&file.name) {
            continue;
        }
        let folder = file.name.rsplit_once('/').map(|(folder, _)| folder);
        match split_part(&file.name) {
            Some(part) => {
                let model = &file.name[..part.start];
                let name = match folder {
                    Some(folder) => folder.to_string(),
                    None => model.to_string(),
                };
                if folder.is_none() && whole.contains(&name) {
                    // A merged file and its parts both exist: llama.cpp reads
                    // the whole file, so the parts are not a second variant.
                    continue;
                }
                let target = targets.entry(name.clone()).or_insert_with(|| GgufTarget {
                    name,
                    files: Vec::new(),
                    expected_parts: part.count,
                });
                target.expected_parts = target.expected_parts.max(part.count);
                target.files.push(file.name.clone());
            }
            None if folder.is_none() => {
                let name = file.name[..file.name.len() - ".gguf".len()].to_string();
                targets.entry(name.clone()).or_insert_with(|| GgufTarget {
                    name,
                    files: vec![file.name.clone()],
                    expected_parts: 1,
                });
            }
            // A whole GGUF inside a subfolder is not a model target: it is a
            // projector, a draft, or another companion.
            None => {}
        }
    }
    let mut rows: Vec<GgufTarget> = targets.into_values().collect();
    for target in &mut rows {
        target.files.sort();
    }
    rows.sort_by(|left, right| left.name.cmp(&right.name));
    rows
}

/// The shared n-gram tables a split build may need to complete its parts,
/// best first: BF16 is what upstream recommends, Q8_0 is the smaller choice.
pub(crate) fn ngram_options(files: &[HubFile]) -> Vec<HubCompanionOption> {
    let mut rows: Vec<&HubFile> = files
        .iter()
        .filter(|file| is_ngram_file(&file.name))
        .collect();
    rows.sort_by(|left, right| {
        let rank = |name: &str| {
            let lower = name.to_ascii_lowercase();
            if lower.contains("bf16") {
                0
            } else if lower.contains("q8_0") {
                1
            } else if lower.contains("f16") {
                2
            } else {
                3
            }
        };
        rank(&left.name)
            .cmp(&rank(&right.name))
            .then_with(|| right.bytes.cmp(&left.bytes))
            .then_with(|| left.name.cmp(&right.name))
    });
    rows.into_iter()
        .enumerate()
        .map(|(index, file)| HubCompanionOption {
            id: file.name.clone(),
            label: base_name(&file.name).to_string(),
            bytes: file.bytes,
            recommended: index == 0,
            sha256: file.sha256.clone(),
            etag: file.etag.clone(),
        })
        .collect()
}

/// The part of each target's name that tells the builds apart, which is what
/// the UI and the Splash installer select. A repository of one target keeps
/// its full name.
fn variant_tags(names: &[String]) -> Vec<String> {
    if names.len() < 2 {
        return names.to_vec();
    }
    let mut prefix = names[0].len();
    for name in &names[1..] {
        let mut length = 0;
        for (left, right) in names[0].chars().zip(name.chars()) {
            if left != right {
                break;
            }
            length += left.len_utf8();
        }
        prefix = prefix.min(length);
    }
    // Cut at a word boundary so a tag never starts in the middle of a token.
    let cut = names[0][..prefix]
        .rfind('-')
        .map(|index| index + 1)
        .unwrap_or(0);
    let tags: Vec<String> = names
        .iter()
        .map(|name| {
            let tag = name[cut..].trim_start_matches('-').to_string();
            if tag.is_empty() {
                name.clone()
            } else {
                tag
            }
        })
        .collect();
    if tags.iter().collect::<std::collections::HashSet<_>>().len() == tags.len() {
        tags
    } else {
        // Two names share a suffix: only the full name selects one.
        names.to_vec()
    }
}

fn gguf_variants(files: &[HubFile]) -> (Vec<HubVariant>, Vec<HubCompanion>) {
    let targets = gguf_targets(files);
    let names: Vec<String> = targets.iter().map(|target| target.name.clone()).collect();
    let tags = variant_tags(&names);
    let variants: Vec<HubVariant> = targets
        .iter()
        .zip(tags)
        .map(|(target, tag)| HubVariant {
            id: tag,
            label: target.name.clone(),
            bytes: target
                .files
                .iter()
                .filter_map(|name| files.iter().find(|file| &file.name == name))
                .map(|file| file.bytes)
                .sum(),
            parts: target.files.len() as u32,
            missing_parts: target.missing_parts(),
        })
        .collect();
    let options = ngram_options(files);
    let required = variants.iter().any(|variant| variant.missing_parts > 0);
    // An n-gram table only belongs to the picker when a build is incomplete
    // without it: a complete build does not need one, and offering it would
    // download tens of gigabytes for no engine to read.
    let companions = if options.is_empty() || !required {
        Vec::new()
    } else {
        vec![HubCompanion {
            kind: "ngram".into(),
            label: "n-gram 表".into(),
            required,
            options,
        }]
    };
    (variants, companions)
}

/// A 64-character hex digest is the only shape the downloader will verify
/// against; anything else is treated as an opaque change token.
fn valid_sha256(value: Option<&str>) -> Option<String> {
    let value = value?.trim().to_ascii_lowercase();
    (value.len() == 64 && value.chars().all(|ch| ch.is_ascii_hexdigit())).then_some(value)
}

/// Git blob ids are 40 hex characters today, but the exact length is not part
/// of the contract. Only reject empty or absurdly long values so a malformed
/// response cannot bloat the download manifest.
fn valid_change_token(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    (value.len() >= 8 && value.len() <= 128).then(|| value.to_string())
}

pub async fn repo(state: &Arc<AppState>, repo: &str, source: &str) -> HubRepo {
    if normalized_source(source) == "modelScope" {
        return model_scope_repo(&state.http, &model_scope_endpoint(), repo).await;
    }
    if !crate::paths::is_safe_repository(repo) {
        return HubRepo {
            id: repo.to_string(),
            format: "unknown".into(),
            kind: "model".into(),
            size: 0,
            files: Vec::new(),
            variants: Vec::new(),
            companions: Vec::new(),
            requires_variant: false,
            gated: false,
            tags: Vec::new(),
            library: None,
            suggested_engines: Vec::new(),
            error: Some("仓库 id 必须是 owner/name".into()),
        };
    }
    let base = match normalized_source(source) {
        "hfMirror" => "https://hf-mirror.com".to_string(),
        _ => state.settings.read().value.hf_base().to_string(),
    };
    let mut request = state
        .http
        .get(format!("{base}/api/models/{repo}"))
        .query(&[("blobs", "true")]);
    let token = state.settings.read().value.hf_token.clone();
    if !token.is_empty() {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let response = request
        .timeout(std::time::Duration::from_secs(40))
        .send()
        .await;
    let response = match response {
        Ok(response) => response,
        Err(error) => {
            return empty_repo(repo, Some(format!("读取仓库失败：{error}")));
        }
    };
    if !response.status().is_success() {
        return empty_repo(
            repo,
            Some(format!("读取仓库失败：HTTP {}", response.status().as_u16())),
        );
    }
    let raw: RawModel = match response.json().await {
        Ok(row) => row,
        Err(error) => return empty_repo(repo, Some(format!("仓库响应无效：{error}"))),
    };
    let mut files: Vec<HubFile> = raw
        .siblings
        .iter()
        .filter(|file| !file.rfilename.is_empty())
        .map(|file| HubFile {
            name: file.rfilename.clone(),
            bytes: file
                .size
                .max(file.lfs.as_ref().map(|lfs| lfs.size).unwrap_or(0)),
            lfs: file.lfs.is_some(),
            sha256: file
                .lfs
                .as_ref()
                .and_then(|lfs| valid_sha256(lfs.sha256.as_deref().or(lfs.oid.as_deref()))),
            etag: valid_change_token(file.blob_id.as_deref()),
        })
        .collect();
    files.sort_by_key(|file| std::cmp::Reverse(file.bytes));
    let kind = repository_kind(&raw.tags, &raw.id);
    // Draft heads are not launch targets, but a GGUF head still has quantized
    // builds the user must pick before the dedicated installer downloads it.
    let (variants, companions) = gguf_variants(&files);
    let has_gguf = files
        .iter()
        .any(|file| file.name.to_ascii_lowercase().ends_with(".gguf") && !is_projector(&file.name));
    let format = if has_gguf {
        "gguf".to_string()
    } else {
        detect_format(&raw.tags, raw.library_name.as_deref(), repo)
    };
    let size = files.iter().map(|file| file.bytes).sum();
    let suggested_engines = if kind == "draft" {
        vec!["splash".into()]
    } else {
        match format.as_str() {
            "gguf" => vec!["splash".into(), "mlx-serve".into()],
            "mlx" => vec!["omlx".into(), "mlx-serve".into()],
            _ => Vec::new(),
        }
    };
    let requires_variant = variants.len() > 1;
    HubRepo {
        id: raw.id,
        format,
        kind: kind.into(),
        size,
        files,
        variants,
        companions,
        requires_variant,
        gated: gated(&raw.gated),
        tags: raw.tags,
        library: raw.library_name,
        suggested_engines,
        error: None,
    }
}

pub fn default_download_source(value: &str) -> &'static str {
    match normalized_source(value) {
        "hfMirror" => "hfMirror",
        _ => "huggingFace",
    }
}

pub fn normalized_source(value: &str) -> &'static str {
    match value
        .trim()
        .to_ascii_lowercase()
        .replace(['-', '_'], "")
        .as_str()
    {
        "modelscope" | "ms" => "modelScope",
        "hfmirror" | "mirror" => "hfMirror",
        _ => "huggingFace",
    }
}

pub fn model_scope_endpoint() -> String {
    crate::paths::env_var_string("MODELSCOPE_ENDPOINT")
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "https://www.modelscope.cn".into())
        .trim_end_matches('/')
        .to_string()
}

fn model_scope_url(base: &str, segments: &[&str]) -> Result<url::Url, String> {
    let mut url = url::Url::parse(base).map_err(|error| format!("ModelScope 地址无效：{error}"))?;
    {
        let mut path = url
            .path_segments_mut()
            .map_err(|_| "ModelScope 地址不能作为基础路径".to_string())?;
        for segment in segments {
            path.push(segment);
        }
    }
    Ok(url)
}

fn model_scope_repo_segments(repo: &str) -> Result<(&str, &str), String> {
    if !crate::paths::is_safe_repository(repo) {
        return Err("仓库 id 要写成 owner/repo".into());
    }
    let base = crate::paths::repository_base(repo);
    let (owner, name) = base
        .split_once('/')
        .ok_or_else(|| "仓库 id 要写成 owner/repo".to_string())?;
    Ok((owner, name))
}

async fn model_scope_json(client: &reqwest::Client, url: url::Url) -> Result<Value, String> {
    let response = client
        .get(url)
        .timeout(std::time::Duration::from_secs(40))
        .header("Accept", "application/json")
        .header("User-Agent", "MINA")
        .send()
        .await
        .map_err(|error| format!("读取 ModelScope 失败：{error}"))?;
    let status = response.status();
    match status.as_u16() {
        200..=299 => {}
        401 | 403 => return Err("这个 ModelScope 仓库需要登录或授权".into()),
        404 => return Err("ModelScope 上没有这个仓库".into()),
        429 => return Err("ModelScope 请求太频繁，稍等一下再搜".into()),
        _ => return Err(format!("ModelScope 返回 HTTP {}", status.as_u16())),
    }
    response
        .json()
        .await
        .map_err(|error| format!("无法解析 ModelScope 的响应：{error}"))
}

fn value_string(item: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        item.get(*key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    })
}

fn value_u64(item: &Value, keys: &[&str]) -> u64 {
    keys.iter()
        .find_map(|key| {
            let value = item.get(*key)?;
            value
                .as_u64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        })
        .unwrap_or(0)
}

fn model_scope_tags(item: &Value) -> Vec<String> {
    item.get("tags")
        .or_else(|| item.get("Tags"))
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn model_scope_library(tags: &[String]) -> Option<String> {
    let libraries: Vec<String> = tags
        .iter()
        .filter_map(|tag| tag.strip_prefix("library:"))
        .map(|tag| tag.to_ascii_lowercase())
        .collect();
    if libraries.iter().any(|value| value == "gguf") {
        return Some("gguf".into());
    }
    if libraries.iter().any(|value| value == "mlx") {
        return Some("mlx".into());
    }
    libraries.into_iter().next()
}

fn model_scope_item(item: &Value) -> Option<HubItem> {
    let id = value_string(item, &["id", "Id", "ID"])?;
    let mut tags = model_scope_tags(item);
    let library = model_scope_library(&tags);
    if let Some(library) = library.as_ref() {
        if !tags.iter().any(|tag| tag.eq_ignore_ascii_case(library)) {
            tags.push(library.clone());
        }
    } else if tags.iter().any(|tag| tag == "custom_tag:gguf")
        && !tags.iter().any(|tag| tag == "gguf")
    {
        tags.push("gguf".into());
    }
    if let Some(license) = value_string(item, &["license", "License"]) {
        if !tags.iter().any(|tag| tag.starts_with("license:")) {
            tags.push(format!("license:{license}"));
        }
    }
    let format = detect_format(&tags, library.as_deref(), &id);
    let kind = repository_kind(&tags, &id);
    let gated = match item.get("gated").or_else(|| item.get("Gated")) {
        Some(Value::Bool(value)) => *value,
        Some(Value::String(value)) => !value.is_empty() && value != "false",
        _ => false,
    };
    let bytes = value_u64(item, &["file_size", "fileSize", "FileSize"]);
    Some(HubItem {
        id,
        downloads: value_u64(item, &["downloads", "Downloads"]),
        likes: value_u64(item, &["likes", "Likes"]),
        last_modified: value_string(item, &["last_modified", "lastModified", "LastModified"]),
        pipeline_tag: item
            .get("tasks")
            .or_else(|| item.get("Tasks"))
            .and_then(Value::as_array)
            .and_then(|rows| rows.first())
            .and_then(Value::as_str)
            .map(str::to_string),
        library,
        tags,
        format,
        kind: kind.into(),
        gated,
        bytes: (bytes > 0).then_some(bytes),
    })
}

async fn model_scope_search(
    client: &reqwest::Client,
    endpoint: &str,
    query: &str,
    sort: &str,
    format: &str,
    page: u32,
) -> HubPage {
    let source_label = "ModelScope".to_string();
    let mut text = query.trim().to_string();
    if format == "gguf" && !text.to_ascii_lowercase().contains("gguf") {
        text = if text.is_empty() {
            "GGUF".into()
        } else {
            format!("{text} GGUF")
        };
    } else if format == "mlx" && !text.to_ascii_lowercase().contains("mlx") {
        text = if text.is_empty() {
            "MLX".into()
        } else {
            format!("{text} MLX")
        };
    } else if format == "draft" && !text.to_ascii_lowercase().contains("dflash") {
        text = if text.is_empty() {
            "DFlash2".into()
        } else {
            format!("{text} DFlash2")
        };
    }
    let url = match model_scope_url(endpoint, &["openapi", "v1", "models"]) {
        Ok(mut url) => {
            url.query_pairs_mut()
                .append_pair("search", &text)
                .append_pair("page_number", &(page + 1).to_string())
                .append_pair("page_size", "20");
            if sort == "downloads" {
                url.query_pairs_mut().append_pair("sort", "downloads");
            }
            url
        }
        Err(error) => {
            return HubPage {
                items: Vec::new(),
                page,
                has_more: false,
                source: source_label,
                error: Some(error),
            }
        }
    };
    let payload = match model_scope_json(client, url).await {
        Ok(payload) => payload,
        Err(error) => {
            return HubPage {
                items: Vec::new(),
                page,
                has_more: false,
                source: source_label,
                error: Some(error),
            }
        }
    };
    let data = payload.get("data").or_else(|| payload.get("Data"));
    let raw: Vec<&Value> = data
        .and_then(|data| data.get("models").or_else(|| data.get("Models")))
        .and_then(Value::as_array)
        .map(|rows| rows.iter().collect())
        .or_else(|| {
            data.and_then(Value::as_array)
                .map(|rows| rows.iter().collect())
        })
        .unwrap_or_default();
    let total = data
        .map(|data| value_u64(data, &["total_count", "totalCount", "TotalCount"]))
        .unwrap_or(0);
    let mut items: Vec<HubItem> = raw
        .into_iter()
        .filter_map(model_scope_item)
        .filter(|item| !item.gated)
        .filter(|item| item.format != "unknown" || item.kind == "draft")
        .filter(|item| match format {
            "" => true,
            "draft" => item.kind == "draft",
            _ => item.format == format,
        })
        .collect();
    items.sort_by(|left, right| {
        if sort == "likes" {
            right.likes.cmp(&left.likes)
        } else if sort == "modified" {
            right.last_modified.cmp(&left.last_modified)
        } else {
            right.downloads.cmp(&left.downloads)
        }
    });
    let has_more = if total > 0 {
        ((page as u64 + 1) * 20) < total
    } else {
        items.len() >= 20
    };
    HubPage {
        items,
        page,
        has_more,
        source: source_label,
        error: None,
    }
}

pub async fn model_scope_files(
    client: &reqwest::Client,
    repo: &str,
) -> Result<(Vec<HubFile>, String), String> {
    model_scope_files_with(client, &model_scope_endpoint(), repo).await
}

async fn model_scope_files_with(
    client: &reqwest::Client,
    endpoint: &str,
    repo: &str,
) -> Result<(Vec<HubFile>, String), String> {
    let (owner, name) = model_scope_repo_segments(repo)?;
    let mut last_error = None;
    for revision in ["master", "main"] {
        let url = model_scope_url(
            endpoint,
            &["api", "v1", "models", owner, name, "repo", "files"],
        )?;
        let mut url = url;
        url.query_pairs_mut()
            .append_pair("Revision", revision)
            .append_pair("Recursive", "true");
        match model_scope_json(client, url).await {
            Ok(payload) => {
                let rows = payload
                    .get("Data")
                    .or_else(|| payload.get("data"))
                    .and_then(|data| data.get("Files").or_else(|| data.get("files")))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut files: Vec<HubFile> = rows
                    .iter()
                    .filter(|row| {
                        row.get("Type")
                            .or_else(|| row.get("type"))
                            .and_then(Value::as_str)
                            .map(|kind| kind == "blob")
                            .unwrap_or(true)
                    })
                    .filter_map(|row| {
                        let path = value_string(row, &["Path", "path"])?;
                        let name = path.trim_start_matches('/').to_string();
                        if name.is_empty() {
                            return None;
                        }
                        Some(HubFile {
                            name,
                            bytes: value_u64(row, &["Size", "size"]),
                            lfs: false,
                            // ModelScope reports a real content SHA-256 for
                            // both LFS and ordinary blobs, so updates can be
                            // matched and downloads verified the same way as
                            // Hugging Face LFS files.
                            sha256: valid_sha256(
                                value_string(row, &["Sha256", "sha256", "SHA256"]).as_deref(),
                            ),
                            etag: None,
                        })
                    })
                    .collect();
                files.sort_by_key(|file| std::cmp::Reverse(file.bytes));
                return Ok((files, revision.to_string()));
            }
            Err(error) => {
                if error.contains("404") || error.contains("没有这个仓库") {
                    last_error = Some(error);
                    continue;
                }
                return Err(error);
            }
        }
    }
    Err(last_error.unwrap_or_else(|| "无法读取 ModelScope 文件清单".into()))
}

pub fn model_scope_resolve_url(repo: &str, revision: &str, path: &str) -> Result<String, String> {
    model_scope_resolve_url_at(&model_scope_endpoint(), repo, revision, path)
}

fn model_scope_resolve_url_at(
    endpoint: &str,
    repo: &str,
    revision: &str,
    path: &str,
) -> Result<String, String> {
    let (owner, name) = model_scope_repo_segments(repo)?;
    let mut pieces = vec!["models", owner, name, "resolve", revision];
    pieces.extend(path.split('/').filter(|part| !part.is_empty()));
    model_scope_url(endpoint, &pieces).map(|url| url.to_string())
}

async fn model_scope_repo(client: &reqwest::Client, endpoint: &str, repo: &str) -> HubRepo {
    if !crate::paths::is_safe_repository(repo) {
        return empty_repo(repo, Some("仓库 id 必须是 owner/name".into()));
    }
    let (owner, name) = match model_scope_repo_segments(repo) {
        Ok(parts) => parts,
        Err(error) => return empty_repo(repo, Some(error)),
    };
    let detail_url = match model_scope_url(endpoint, &["openapi", "v1", "models", owner, name]) {
        Ok(url) => url,
        Err(error) => return empty_repo(repo, Some(error)),
    };
    let detail_future = model_scope_json(client, detail_url);
    let files_future = model_scope_files_with(client, endpoint, repo);
    let (detail_result, files_result) = tokio::join!(detail_future, files_future);
    let detail = match detail_result {
        Ok(value) => value,
        Err(error) => return empty_repo(repo, Some(error)),
    };
    let (files, _) = match files_result {
        Ok(files) => files,
        Err(error) => return empty_repo(repo, Some(error)),
    };
    let item = detail.get("data").or_else(|| detail.get("Data"));
    let detail_row = item.unwrap_or(&Value::Null);
    let id = value_string(detail_row, &["id", "Id", "ID"]).unwrap_or_else(|| repo.to_string());
    let mut tags = model_scope_tags(detail_row);
    if let Some(license) = value_string(detail_row, &["license", "License"]) {
        if !tags.iter().any(|tag| tag.starts_with("license:")) {
            tags.push(format!("license:{license}"));
        }
    }
    let library = model_scope_library(&tags);
    let kind = repository_kind(&tags, &id);
    let (variants, companions) = gguf_variants(&files);
    let has_gguf = files
        .iter()
        .any(|file| file.name.to_ascii_lowercase().ends_with(".gguf") && !is_projector(&file.name));
    let format = if has_gguf {
        "gguf".to_string()
    } else {
        detect_format(&tags, library.as_deref(), &id)
    };
    let size = files.iter().map(|file| file.bytes).sum();
    let suggested_engines = if kind == "draft" {
        vec!["splash".into()]
    } else {
        match format.as_str() {
            "gguf" => vec!["splash".into(), "mlx-serve".into()],
            "mlx" => vec!["omlx".into(), "mlx-serve".into()],
            _ => Vec::new(),
        }
    };
    let gated = match detail_row.get("gated").or_else(|| detail_row.get("Gated")) {
        Some(Value::Bool(value)) => *value,
        Some(Value::String(value)) => !value.is_empty() && value != "false",
        _ => false,
    };
    let requires_variant = variants.len() > 1;
    HubRepo {
        id,
        format,
        kind: kind.into(),
        size,
        files,
        variants,
        companions,
        requires_variant,
        gated,
        tags,
        library,
        suggested_engines,
        error: None,
    }
}

fn empty_repo(id: &str, error: Option<String>) -> HubRepo {
    HubRepo {
        id: id.to_string(),
        format: "unknown".into(),
        kind: "model".into(),
        size: 0,
        files: Vec::new(),
        variants: Vec::new(),
        companions: Vec::new(),
        requires_variant: false,
        gated: false,
        tags: Vec::new(),
        library: None,
        suggested_engines: Vec::new(),
        error,
    }
}

fn gated(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::String(value) => !value.is_empty() && value != "false",
        _ => false,
    }
}

/// A repository whose weights are an auxiliary DFlash2 draft head. Its Hub
/// tags name the role (`draft-model`, `dflash2`), and released heads also carry
/// the family name in the repository name (`Qwen4-35B-A3B-DFlash2`).
fn repository_kind(tags: &[String], id: &str) -> &'static str {
    let name = id.rsplit('/').next().unwrap_or(id).to_ascii_lowercase();
    let tagged = tags.iter().any(|tag| {
        matches!(
            tag.to_ascii_lowercase().as_str(),
            "draft-model" | "dflash2" | "draft"
        )
    });
    if name.contains("dflash") || tagged {
        "draft"
    } else {
        "model"
    }
}

fn detect_format(tags: &[String], library: Option<&str>, id: &str) -> String {
    let lower_tags: Vec<String> = tags.iter().map(|tag| tag.to_ascii_lowercase()).collect();
    let library = library.unwrap_or("").to_ascii_lowercase();
    if lower_tags.iter().any(|tag| tag == "gguf")
        || library == "gguf"
        || id.to_ascii_lowercase().contains("gguf")
    {
        return "gguf".into();
    }
    if lower_tags.iter().any(|tag| tag == "mlx")
        || library == "mlx"
        || id.to_ascii_lowercase().contains("-mlx")
    {
        return "mlx".into();
    }
    "unknown".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_detection_prefers_gguf_evidence() {
        assert_eq!(detect_format(&["gguf".into()], None, "owner/repo"), "gguf");
        assert_eq!(detect_format(&["mlx".into()], None, "owner/repo"), "mlx");
        assert_eq!(detect_format(&[], Some("mlx"), "owner/repo"), "mlx");
        assert_eq!(detect_format(&[], None, "owner/repo-GGUF"), "gguf");
        assert_eq!(detect_format(&[], None, "owner/repo"), "unknown");
    }

    #[test]
    fn model_scope_sources_and_resolve_urls_are_normalized() {
        assert_eq!(normalized_source("ModelScope"), "modelScope");
        assert_eq!(normalized_source("modelscope"), "modelScope");
        assert_eq!(normalized_source("hf-mirror"), "hfMirror");
        assert_eq!(normalized_source("huggingface"), "huggingFace");
        assert_eq!(default_download_source("modelscope"), "huggingFace");
        assert_eq!(default_download_source("hf-mirror"), "hfMirror");
        assert_eq!(
            model_scope_resolve_url_at(
                "https://ms.example",
                "acme/engine",
                "master",
                "dir/model Q4.gguf"
            )
            .unwrap(),
            "https://ms.example/models/acme/engine/resolve/master/dir/model%20Q4.gguf"
        );
    }

    #[tokio::test]
    async fn model_scope_search_and_repo_map_to_hub_shapes() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = vec![0u8; 8192];
                let count = socket.read(&mut request).await.unwrap();
                let text = String::from_utf8_lossy(&request[..count]);
                let path = text
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .split('?')
                    .next()
                    .unwrap_or("/")
                    .to_string();
                let body = if path.ends_with("/repo/files") {
                    r#"{"Code":200,"Data":{"Files":[{"Path":"model-Q4.gguf","Size":100,"Type":"blob"},{"Path":"mmproj.gguf","Size":10,"Type":"blob"},{"Path":"README.md","Size":5,"Type":"blob"}]}}"#
                } else if path.ends_with("/acme/engine") {
                    r#"{"success":true,"data":{"id":"acme/engine","tags":["library:gguf"],"gated":false,"license":"apache-2.0"}}"#
                } else {
                    r#"{"success":true,"data":{"models":[{"id":"acme/engine","downloads":12,"likes":3,"tags":["library:gguf"],"file_size":115,"gated":false,"last_modified":"2026-11-20T00:00:00Z"},{"id":"acme/secret","gated":true,"tags":["library:gguf"]},{"id":"acme/plain","tags":[]}],"total_count":3}}"#
                };
                let response = format!(
                    "HTTP/1.1 200 OK
Content-Type: application/json
Content-Length: {}
Connection: close

{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let client = reqwest::Client::new();
        let base = format!("http://{address}");
        let page = model_scope_search(&client, &base, "engine", "downloads", "gguf", 0).await;
        assert!(page.error.is_none());
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, "acme/engine");
        assert_eq!(page.items[0].format, "gguf");
        assert_eq!(page.items[0].downloads, 12);
        assert_eq!(page.items[0].bytes, Some(115));
        assert!(!page.has_more);

        let repo = model_scope_repo(&client, &base, "acme/engine").await;
        assert!(repo.error.is_none());
        assert_eq!(repo.format, "gguf");
        assert_eq!(repo.files.len(), 3);
        assert_eq!(repo.variants.len(), 1);
        assert_eq!(repo.variants[0].id, "model-Q4");
        assert_eq!(repo.size, 115);
        server.await.unwrap();
    }

    #[test]
    fn draft_repositories_keep_their_unknown_weight_format() {
        let tags: Vec<String> = ["transformers", "safetensors", "draft-model", "dflash2"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let id = "incoai/Qwen4-35B-A3B-DFlash2";
        assert_eq!(detect_format(&tags, Some("transformers"), id), "unknown");
        assert_eq!(repository_kind(&tags, id), "draft");
        assert_eq!(
            repository_kind(&["transformers".to_string()], "incoai/Llama-4B"),
            "model"
        );
    }

    #[tokio::test]
    async fn hugging_face_search_keeps_draft_heads_without_gguf_or_mlx() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0u8; 8192];
            let count = socket.read(&mut request).await.unwrap();
            let text = String::from_utf8_lossy(&request[..count]);
            assert!(text.contains("filter=draft-model"), "{text}");
            let body = r#"[{"id":"acme/main-GGUF","private":false,"downloads":99,"tags":["gguf"],"library_name":"gguf","siblings":[{"rfilename":"model.gguf","size":50}]},{"id":"incoai/Qwen4-35B-A3B-DFlash2","private":false,"downloads":12,"tags":["transformers","safetensors","draft-model","dflash2"],"library_name":"transformers","siblings":[{"rfilename":"config.json","size":2},{"rfilename":"model.safetensors","size":100}]}]"#;
            let response = format!(
                "HTTP/1.1 200 OK
Content-Type: application/json
Content-Length: {}
Connection: close

{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        let client = reqwest::Client::new();
        let base = format!("http://{address}");
        let page = hugging_face_search(
            &client,
            &base,
            "",
            "incoai/Qwen4-35B-A3B-DFlash2",
            "downloads",
            "draft",
            0,
            "Hugging Face",
        )
        .await;
        server.await.unwrap();
        assert!(page.error.is_none());
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, "incoai/Qwen4-35B-A3B-DFlash2");
        assert_eq!(page.items[0].kind, "draft");
        assert_eq!(page.items[0].format, "unknown");
        assert_eq!(page.items[0].bytes, Some(102));
    }

    #[test]
    fn browse_merges_formats_without_duplicates() {
        let item = |id: &str, format: &str, downloads: u64| HubItem {
            id: id.into(),
            downloads,
            likes: 0,
            last_modified: None,
            pipeline_tag: None,
            library: None,
            tags: vec![format.into()],
            format: format.into(),
            kind: "model".into(),
            gated: false,
            bytes: None,
        };
        let page = |items: Vec<HubItem>| HubPage {
            items,
            page: 0,
            has_more: true,
            source: "Test".into(),
            error: None,
        };
        let merged = merge_browse(
            vec![
                page(vec![item("a/gguf", "gguf", 10), item("shared", "gguf", 30)]),
                page(vec![item("b/mlx", "mlx", 20), item("shared", "mlx", 30)]),
            ],
            "downloads",
            "Test",
        );
        assert_eq!(merged.items.len(), 3);
        assert_eq!(merged.items[0].id, "shared");
        assert_eq!(merged.items[1].id, "b/mlx");
        assert_eq!(merged.items[2].id, "a/gguf");
        assert!(!merged.has_more);
    }

    #[test]
    fn browse_reports_error_only_when_nothing_to_show() {
        let failed = HubPage {
            items: Vec::new(),
            page: 0,
            has_more: false,
            source: "Test".into(),
            error: Some("offline".into()),
        };
        let empty = HubPage {
            items: Vec::new(),
            page: 0,
            has_more: false,
            source: "Test".into(),
            error: None,
        };
        assert_eq!(
            merge_browse(vec![failed.clone(), empty], "downloads", "Test").error,
            Some("offline".into())
        );
        let ready = HubPage {
            items: vec![HubItem {
                id: "a/one".into(),
                format: "gguf".into(),
                ..HubItem::default()
            }],
            page: 0,
            has_more: false,
            source: "Test".into(),
            error: None,
        };
        assert!(merge_browse(vec![failed, ready], "downloads", "Test")
            .error
            .is_none());
    }

    #[test]
    fn gated_values_are_tolerant() {
        assert!(gated(&Value::Bool(true)));
        assert!(gated(&Value::String("auto".into())));
        assert!(!gated(&Value::String("false".into())));
        assert!(!gated(&Value::Null));
    }

    fn file(name: &str, bytes: u64) -> HubFile {
        HubFile {
            name: name.into(),
            bytes,
            lfs: true,
            sha256: None,
            etag: None,
        }
    }

    fn split_release() -> Vec<HubFile> {
        vec![
            file("Qwen4-35B-A3B-GSQ-RCO-IQ2_S-00001-of-00002.gguf", 13),
            file("Qwen4-35B-A3B-GSQ-RCO-Q2_K_XL-00001-of-00002.gguf", 14),
            file("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf", 15),
            file("Qwen4-35B-A3B-GSQ-RCO-IQ3_S-00001-of-00002.gguf", 16),
            file("ngram/Qwen4-35B-A3B-ngram-BF16.gguf", 40),
            file("ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf", 21),
            file("mmproj-Qwen4-BF16.gguf", 1),
            file("tensor-allocation/Qwen4.rco-allocation.txt", 1),
            file("README.md", 1),
        ]
    }

    #[test]
    fn split_parts_group_into_builds_with_one_ngram_companion() {
        let (variants, companions) = gguf_variants(&split_release());
        let ids: Vec<&str> = variants.iter().map(|variant| variant.id.as_str()).collect();
        assert_eq!(ids, ["IQ2_S", "IQ3_S", "IQ3_XXS", "Q2_K_XL"]);
        assert!(variants
            .iter()
            .all(|variant| variant.parts == 1 && variant.missing_parts == 1));
        assert_eq!(variants[2].bytes, 15);
        assert_eq!(variants[2].label, "Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS");
        assert_eq!(companions.len(), 1);
        assert!(companions[0].required);
        assert_eq!(
            companions[0].options[0].label,
            "Qwen4-35B-A3B-ngram-BF16.gguf"
        );
        assert!(companions[0].options[0].recommended);
        assert_eq!(
            companions[0].options[1].label,
            "Qwen4-35B-A3B-ngram-Q8_0.gguf"
        );
    }

    #[test]
    fn complete_split_does_not_require_a_companion() {
        let mut files = split_release();
        for (index, name) in [
            "Qwen4-35B-A3B-GSQ-RCO-IQ2_S-00002-of-00002.gguf",
            "Qwen4-35B-A3B-GSQ-RCO-Q2_K_XL-00002-of-00002.gguf",
            "Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00002-of-00002.gguf",
            "Qwen4-35B-A3B-GSQ-RCO-IQ3_S-00002-of-00002.gguf",
        ]
        .into_iter()
        .enumerate()
        {
            files.insert(index + 1, file(name, 41));
        }
        let (variants, companions) = gguf_variants(&files);
        assert!(variants
            .iter()
            .all(|variant| variant.parts == 2 && variant.missing_parts == 0));
        assert!(companions.is_empty());
    }

    #[test]
    fn a_merged_file_wins_over_its_parts() {
        let files = vec![
            file("model.gguf", 90),
            file("model-00001-of-00002.gguf", 40),
            file("model-00002-of-00002.gguf", 50),
        ];
        let (variants, companions) = gguf_variants(&files);
        assert_eq!(variants.len(), 1);
        assert_eq!(variants[0].id, "model");
        assert_eq!(variants[0].bytes, 90);
        assert!(companions.is_empty());
    }
}
