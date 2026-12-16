// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! GitHub release comparison for the engine page.
//!
//! The embedded `pack-index.json` only knows archives MINA can install on
//! this machine. Upstream repositories release newer versions before a pack is
//! cut, so an engine card that only reads the index can say "latest" while the
//! project has already published something newer. The Atom feed is checked
//! first (no API quota); the REST API and finally `/tags` are fallbacks.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::engine::descriptor::{catalog, EngineDescriptor};
use crate::logs::now_seconds;
use crate::paths::Paths;
use crate::state::AppState;

const CACHE_SECONDS: f64 = 6.0 * 3600.0;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpstreamRelease {
    pub version: String,
    pub tag: String,
    pub title: Option<String>,
    pub published_at: Option<String>,
    pub page_url: String,
    pub prerelease: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpstreamStatus {
    pub engine: String,
    pub repository: String,
    pub installed: Option<String>,
    pub latest: Option<UpstreamRelease>,
    /// `current`, `update` or `unavailable`.
    pub status: String,
    pub error: Option<String>,
    pub checked_at: f64,
    pub cached: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct CacheEntry {
    release: Option<UpstreamRelease>,
    checked_at: f64,
    error: Option<String>,
}

pub struct UpstreamChecker {
    cache: Mutex<BTreeMap<String, CacheEntry>>,
    client: reqwest::Client,
    cache_path: PathBuf,
    /// Guards against multiple background revalidations racing each other.
    refreshing: AtomicBool,
    /// Serializes network refreshes; background and forced checks share it.
    refresh_lock: tokio::sync::Mutex<()>,
}

impl UpstreamChecker {
    pub fn new(paths: &Paths) -> Self {
        let cache_path = paths.upstream_cache_file();
        let cache = std::fs::read_to_string(&cache_path)
            .ok()
            .and_then(|text| serde_json::from_str::<BTreeMap<String, CacheEntry>>(&text).ok())
            .unwrap_or_default();
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            cache: Mutex::new(cache),
            client,
            cache_path,
            refreshing: AtomicBool::new(false),
            refresh_lock: tokio::sync::Mutex::new(()),
        }
    }

    fn save_cache(&self, cache: &BTreeMap<String, CacheEntry>) {
        let Ok(text) = serde_json::to_string(cache) else {
            return;
        };
        if let Some(parent) = self.cache_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let temporary = self
            .cache_path
            .with_extension(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
        if std::fs::write(&temporary, text).is_err() {
            return;
        }
        if std::fs::rename(&temporary, &self.cache_path).is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
    }

    /// One GitHub probe per engine. A successful answer is cached for six hours;
    /// a failed probe keeps the previous answer so a transient 403 does not make
    /// a known update disappear.
    ///
    /// With `force = false`, a cached release is returned immediately even when
    /// stale; stale or missing engine entries are refreshed in the background
    /// and announced via `upstream://changed`. A cold cache still waits for the
    /// first response because there is nothing useful to show yet.
    pub async fn check_all(&self, state: &Arc<AppState>, force: bool) -> Vec<UpstreamStatus> {
        if !force {
            let now = now_seconds();
            let cache = self.cache.lock().clone();
            let (rows, stale) =
                cached_statuses_from(&cache, now, |engine| installed_versions(state, &engine.id));
            if !rows.is_empty() {
                if stale {
                    self.spawn_refresh(state);
                }
                return rows;
            }
        }
        self.refresh_all(state).await
    }

    async fn refresh_all(&self, state: &Arc<AppState>) -> Vec<UpstreamStatus> {
        let _guard = self.refresh_lock.lock().await;
        // Four engines checking in parallel keeps an offline network from
        // turning one page visit into four consecutive 20-second timeouts.
        let checks = catalog()
            .into_iter()
            .map(|engine| async move { self.check_one(state, &engine, true).await });
        futures_util::future::join_all(checks)
            .await
            .into_iter()
            .flatten()
            .collect()
    }

    fn spawn_refresh(&self, state: &Arc<AppState>) {
        if self.refreshing.swap(true, AtomicOrdering::AcqRel) {
            return;
        }
        let state = Arc::clone(state);
        tokio::spawn(async move {
            let rows = state.upstream.refresh_all(&state).await;
            state
                .upstream
                .refreshing
                .store(false, AtomicOrdering::Release);
            state.emit("upstream://changed", rows);
        });
    }

    async fn check_one(
        &self,
        state: &Arc<AppState>,
        engine: &crate::engine::descriptor::EngineDescriptor,
        force: bool,
    ) -> Option<UpstreamStatus> {
        let repository = repository_for(engine);
        let installed = installed_versions(state, &engine.id);
        let now = now_seconds();

        if !force {
            let cached = self.cache.lock().get(&repository).cloned();
            if let Some(cached) = cached {
                if cache_entry_fresh(&cached, now) {
                    return Some(status_for(
                        engine,
                        &repository,
                        installed,
                        cached.release,
                        cached.error,
                        cached.checked_at,
                        true,
                    ));
                }
            }
        }

        match self.fetch(&repository).await {
            Ok(release) => {
                {
                    let mut cache = self.cache.lock();
                    cache.insert(
                        repository.clone(),
                        CacheEntry {
                            release: Some(release.clone()),
                            checked_at: now,
                            error: None,
                        },
                    );
                    self.save_cache(&cache);
                }
                Some(status_for(
                    engine,
                    &repository,
                    installed,
                    Some(release),
                    None,
                    now,
                    false,
                ))
            }
            Err(error) => {
                let cached = self.cache.lock().get(&repository).cloned();
                if let Some(cached) = cached {
                    Some(status_for(
                        engine,
                        &repository,
                        installed,
                        cached.release,
                        Some(error),
                        cached.checked_at,
                        true,
                    ))
                } else {
                    Some(status_for(
                        engine,
                        &repository,
                        installed,
                        None,
                        Some(error),
                        now,
                        false,
                    ))
                }
            }
        }
    }

    async fn fetch(&self, repository: &str) -> Result<UpstreamRelease, String> {
        self.fetch_with_bases(repository, &web_base(), &api_base())
            .await
    }

    async fn fetch_with_bases(
        &self,
        repository: &str,
        web_base: &str,
        api_base: &str,
    ) -> Result<UpstreamRelease, String> {
        let web_base = web_base.trim_end_matches('/');
        let api_base = api_base.trim_end_matches('/');
        let atom_error = match self.atom_latest(repository, web_base).await {
            Ok(Some(release)) => return Ok(release),
            Ok(None) => None,
            Err(error) => Some(error),
        };

        match self.releases(repository, api_base).await {
            Ok(Some(release)) => return Ok(release),
            Ok(None) => {}
            Err(error) => {
                // `/tags` is the last chance for repositories that publish
                // tags without cutting releases.
                if let Ok(Some(release)) = self.tags(repository, api_base).await {
                    return Ok(release);
                }
                return Err(match atom_error {
                    Some(atom) => format!("{error}；Atom：{atom}"),
                    None => error,
                });
            }
        }
        if let Ok(Some(release)) = self.tags(repository, api_base).await {
            return Ok(release);
        }
        Err("上游仓库没有发布记录".into())
    }

    async fn atom_latest(
        &self,
        repository: &str,
        web_base: &str,
    ) -> Result<Option<UpstreamRelease>, String> {
        let url = format!("{web_base}/{repository}/releases.atom");
        let text = self.get_text(&url).await?;
        let releases = parse_atom_feed(&text, repository, web_base);
        Ok(landing(releases))
    }

    async fn releases(
        &self,
        repository: &str,
        api_base: &str,
    ) -> Result<Option<UpstreamRelease>, String> {
        let url = format!("{api_base}/repos/{repository}/releases?per_page=20");
        let value = self.get_json(&url).await?;
        let Some(rows) = value.as_array() else {
            return Err("GitHub Releases 返回格式不正确".into());
        };
        let releases: Vec<UpstreamRelease> = rows
            .iter()
            .filter(|row| row.get("draft").and_then(Value::as_bool) != Some(true))
            .filter_map(|row| release_from_json(row, repository, api_base))
            .collect();
        Ok(landing(releases))
    }

    async fn tags(
        &self,
        repository: &str,
        api_base: &str,
    ) -> Result<Option<UpstreamRelease>, String> {
        let url = format!("{api_base}/repos/{repository}/tags?per_page=10");
        let value = self.get_json(&url).await?;
        let tag = value
            .as_array()
            .and_then(|rows| rows.first())
            .and_then(|row| row.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let Some(tag) = tag else {
            return Ok(None);
        };
        let version = normalized_version(&tag);
        if version.is_empty() {
            return Ok(None);
        }
        Ok(Some(UpstreamRelease {
            version: version.clone(),
            tag,
            title: None,
            published_at: None,
            page_url: format!("{api_base}/{repository}/releases"),
            prerelease: is_prerelease_version(&version),
        }))
    }

    async fn get_text(&self, url: &str) -> Result<String, String> {
        let mut request = self.client.get(url);
        if let Some(token) = github_token() {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let response = request
            .header("Accept", "text/html,application/atom+xml")
            .header("User-Agent", "MINA")
            .send()
            .await
            .map_err(|error| format!("读取 GitHub 失败：{error}"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(if status.as_u16() == 403 || status.as_u16() == 429 {
                "GitHub 限额已用尽（未登录每小时 60 次）".to_string()
            } else {
                format!("GitHub 返回 HTTP {}", status.as_u16())
            });
        }
        response
            .text()
            .await
            .map_err(|error| format!("读取 GitHub 响应失败：{error}"))
    }

    async fn get_json(&self, url: &str) -> Result<Value, String> {
        let mut request = self.client.get(url);
        if let Some(token) = github_token() {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let response = request
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "MINA")
            .send()
            .await
            .map_err(|error| format!("读取 GitHub API 失败：{error}"))?;
        let status = response.status();
        if status.as_u16() == 403 || status.as_u16() == 429 {
            return Err("GitHub API 限额已用尽（未登录每小时 60 次）".into());
        }
        if !status.is_success() {
            return Err(format!("GitHub API 返回 HTTP {}", status.as_u16()));
        }
        response
            .json()
            .await
            .map_err(|error| format!("GitHub API 响应解析失败：{error}"))
    }
}

fn repository_for(engine: &EngineDescriptor) -> String {
    engine
        .upstream_repository
        .clone()
        .unwrap_or_else(|| engine.id.clone())
}

fn cache_entry_fresh(entry: &CacheEntry, now: f64) -> bool {
    entry.release.is_some() && now - entry.checked_at < CACHE_SECONDS
}

/// Builds the rows served immediately from cache, plus whether any catalog
/// engine is missing or stale and therefore needs a background revalidation.
fn cached_statuses_from(
    cache: &BTreeMap<String, CacheEntry>,
    now: f64,
    mut installed_for: impl FnMut(&EngineDescriptor) -> Vec<String>,
) -> (Vec<UpstreamStatus>, bool) {
    let mut rows = Vec::new();
    let mut stale = false;
    for engine in catalog() {
        let repository = repository_for(&engine);
        let Some(entry) = cache.get(&repository) else {
            stale = true;
            continue;
        };
        let Some(release) = entry.release.clone() else {
            stale = true;
            continue;
        };
        if !cache_entry_fresh(entry, now) {
            stale = true;
        }
        rows.push(status_for(
            &engine,
            &repository,
            installed_for(&engine),
            Some(release),
            entry.error.clone(),
            entry.checked_at,
            true,
        ));
    }
    (rows, stale)
}

fn installed_versions(state: &AppState, engine: &str) -> Vec<String> {
    state
        .packs
        .read()
        .by_engine
        .get(engine)
        .map(|packs| packs.iter().map(|pack| pack.version.clone()).collect())
        .unwrap_or_default()
}

fn status_for(
    engine: &crate::engine::descriptor::EngineDescriptor,
    repository: &str,
    installed: Vec<String>,
    latest: Option<UpstreamRelease>,
    error: Option<String>,
    checked_at: f64,
    cached: bool,
) -> UpstreamStatus {
    let newest = installed
        .iter()
        .max_by(|left, right| compare_versions(left, right))
        .cloned();
    let (status, latest) = match latest {
        Some(release) => {
            let update = newest
                .as_ref()
                .map(|current| compare_versions(&release.version, current) == Ordering::Greater)
                .unwrap_or(true);
            (
                if update { "update" } else { "current" }.to_string(),
                Some(release),
            )
        }
        None => ("unavailable".to_string(), None),
    };
    UpstreamStatus {
        engine: engine.id.clone(),
        repository: repository.to_string(),
        installed: newest,
        latest,
        status,
        error,
        checked_at,
        cached,
    }
}

fn release_from_json(row: &Value, repository: &str, api_base: &str) -> Option<UpstreamRelease> {
    let tag = row.get("tag_name").and_then(Value::as_str)?;
    let version = normalized_version(tag);
    if version.is_empty() {
        return None;
    }
    let page_url = row
        .get("html_url")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("{api_base}/{repository}/releases"));
    Some(UpstreamRelease {
        version: version.clone(),
        tag: tag.to_string(),
        title: row
            .get("name")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string),
        published_at: row
            .get("published_at")
            .and_then(Value::as_str)
            .map(str::to_string),
        page_url,
        prerelease: row
            .get("prerelease")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || is_prerelease_version(&version),
    })
}

fn landing(mut releases: Vec<UpstreamRelease>) -> Option<UpstreamRelease> {
    let stable = releases
        .iter()
        .filter(|release| !release.prerelease)
        .max_by(|left, right| compare_versions(&left.version, &right.version))
        .cloned();
    if stable.is_some() {
        return stable;
    }
    releases
        .drain(..)
        .max_by(|left, right| compare_versions(&left.version, &right.version))
}

fn parse_atom_feed(xml: &str, repository: &str, web_base: &str) -> Vec<UpstreamRelease> {
    let Ok(entry_pattern) = Regex::new(r"(?is)<entry>(.*?)</entry>") else {
        return Vec::new();
    };
    let Ok(link_pattern) = Regex::new(r#"(?is)<link[^>]*rel="alternate"[^>]*href="([^"]+)""#)
    else {
        return Vec::new();
    };
    let Ok(id_pattern) = Regex::new(r"(?is)<id>[^<]*Repository/\d+/([^<]+)</id>") else {
        return Vec::new();
    };
    let Ok(title_pattern) = Regex::new(r"(?is)<title>(.*?)</title>") else {
        return Vec::new();
    };
    let Ok(updated_pattern) = Regex::new(r"(?is)<updated>([^<]+)</updated>") else {
        return Vec::new();
    };

    entry_pattern
        .captures_iter(xml)
        .filter_map(|capture| {
            let entry = capture.get(1)?.as_str();
            let href = link_pattern
                .captures(entry)
                .and_then(|value| value.get(1))
                .map(|value| decode_entities(value.as_str()));
            let id_tag = id_pattern
                .captures(entry)
                .and_then(|value| value.get(1))
                .map(|value| decode_entities(value.as_str()));
            let raw_tag = href
                .as_deref()
                .and_then(|value| value.rsplit('/').next())
                .map(str::to_string)
                .or(id_tag)?;
            let tag = decode_entities(&raw_tag);
            let version = normalized_version(&tag);
            if version.is_empty() {
                return None;
            }
            let title = title_pattern
                .captures(entry)
                .and_then(|value| value.get(1))
                .map(|value| decode_entities(value.as_str()))
                .filter(|value| !value.trim().is_empty());
            let page_url = href
                .clone()
                .unwrap_or_else(|| format!("{web_base}/{repository}/releases"));
            Some(UpstreamRelease {
                version: version.clone(),
                tag,
                title,
                published_at: updated_pattern
                    .captures(entry)
                    .and_then(|value| value.get(1))
                    .map(|value| value.as_str().to_string()),
                page_url,
                prerelease: is_prerelease_version(&version),
            })
        })
        .collect()
}

fn decode_entities(value: &str) -> String {
    let mut result = value.to_string();
    for (entity, replacement) in [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
    ] {
        result = result.replace(entity, replacement);
    }
    result.replace("&amp;", "&")
}

/// Tags are remote input. Only characters that are safe to display and compare
/// survive normalization; this also strips the leading `v` GitHub sometimes
/// includes and sometimes does not.
pub fn normalized_version(tag: &str) -> String {
    let mut version = tag.trim();
    if version.starts_with('v') || version.starts_with('V') {
        version = &version[1..];
    }
    version
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '+'))
        .collect()
}

/// Numeric-aware ordering. A prerelease tail (`-rc1`, inline `0.8.0rc1`,
/// `0.7.3.dev2`) sorts below the bare release; `1.4.10` sorts above `1.4.9`.
pub fn compare_versions(left: &str, right: &str) -> Ordering {
    let left = split_version(left);
    let right = split_version(right);
    for index in 0..left.numbers.len().max(right.numbers.len()) {
        let one = left.numbers.get(index).copied().unwrap_or(0);
        let two = right.numbers.get(index).copied().unwrap_or(0);
        if one != two {
            return one.cmp(&two);
        }
    }
    match (left.prerelease, right.prerelease) {
        (true, false) => return Ordering::Less,
        (false, true) => return Ordering::Greater,
        _ => {}
    }
    left.suffix.cmp(&right.suffix)
}

struct VersionParts {
    numbers: Vec<u64>,
    prerelease: bool,
    suffix: String,
}

fn split_version(value: &str) -> VersionParts {
    let mut trimmed = value.trim();
    if trimmed.starts_with('v') || trimmed.starts_with('V') {
        trimmed = &trimmed[1..];
    }
    let (core, mut suffix) = match trimmed.split_once('-') {
        Some((core, suffix)) => (core, suffix.to_string()),
        None => (trimmed, String::new()),
    };
    let mut numbers = Vec::new();
    for piece in core.split(['.', '_']) {
        let digits: String = piece.chars().take_while(char::is_ascii_digit).collect();
        let tail = &piece[digits.len()..];
        if !digits.is_empty() {
            numbers.push(digits.parse().unwrap_or(0));
        }
        if !tail.is_empty() {
            if suffix.is_empty() {
                suffix = tail.to_string();
            } else {
                suffix.push('.');
                suffix.push_str(tail);
            }
        }
    }
    VersionParts {
        numbers,
        prerelease: !suffix.is_empty(),
        suffix,
    }
}

pub fn is_prerelease_version(version: &str) -> bool {
    let lower = version.to_ascii_lowercase();
    if lower.contains('-') {
        return true;
    }
    ["alpha", "beta", "rc", "preview", "nightly", "canary", "dev"]
        .iter()
        .any(|marker| lower.contains(marker))
}

fn github_token() -> Option<String> {
    ["MINA_GITHUB_TOKEN", "GITHUB_TOKEN", "GH_TOKEN"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
}

fn web_base() -> String {
    crate::paths::env_var_string("GITHUB_WEB")
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "https://github.com".into())
}

fn api_base() -> String {
    crate::paths::env_var_string("GITHUB_API")
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "https://api.github.com".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_sort_numerically_and_prereleases_below_releases() {
        assert_eq!(compare_versions("1.4.10", "1.4.9"), Ordering::Greater);
        assert_eq!(compare_versions("0.8.0", "0.8.0rc1"), Ordering::Greater);
        assert_eq!(compare_versions("0.7.3", "0.7.3.dev2"), Ordering::Greater);
        assert_eq!(compare_versions("26.11.3", "26.11.3"), Ordering::Equal);
        assert_eq!(compare_versions("v1.7.4", "1.7.4"), Ordering::Equal);
    }

    #[test]
    fn normalized_tags_drop_the_v_and_unsafe_characters() {
        assert_eq!(normalized_version("v1.7.4"), "1.7.4");
        assert_eq!(normalized_version("1.2'; rm -rf ~"), "1.2rm-rf");
        assert!(is_prerelease_version("0.8.0rc1"));
        assert!(is_prerelease_version("1.0.0-beta.2"));
        assert!(!is_prerelease_version("1.0.0"));
    }

    #[test]
    fn atom_feed_keeps_stable_release_over_newer_prerelease() {
        let xml = r#"<feed>
          <entry><id>tag:github.com,2008:Repository/1/v1.4.1</id>
            <updated>2026-11-01T00:00:00Z</updated>
            <link rel="alternate" type="text/html" href="https://github.com/acme/engine/releases/tag/v1.4.1"/>
            <title>1.4.1</title></entry>
          <entry><id>tag:github.com,2008:Repository/1/v1.5.0rc1</id>
            <updated>2026-11-20T00:00:00Z</updated>
            <link rel="alternate" type="text/html" href="https://github.com/acme/engine/releases/tag/v1.5.0rc1"/>
            <title>1.5.0rc1</title></entry>
        </feed>"#;
        let rows = parse_atom_feed(xml, "acme/engine", "https://github.com");
        let latest = landing(rows).unwrap();
        assert_eq!(latest.version, "1.4.1");
        assert_eq!(latest.title.as_deref(), Some("1.4.1"));
    }

    #[test]
    fn release_json_marks_inline_prerelease_suffixes() {
        let row = serde_json::json!({
            "tag_name": "0.8.0rc1",
            "name": "0.8.0rc1",
            "html_url": "https://github.com/acme/engine/releases/tag/0.8.0rc1",
            "prerelease": false
        });
        let release = release_from_json(&row, "acme/engine", "https://api.github.com").unwrap();
        assert!(release.prerelease);
        assert_eq!(release.version, "0.8.0rc1");
    }

    #[test]
    fn status_compares_against_the_newest_installed_pack() {
        let descriptor = crate::engine::descriptor::descriptor("splash");
        let release = UpstreamRelease {
            version: "1.7.5".into(),
            tag: "v1.7.5".into(),
            page_url: "https://github.com/incoai/splash/releases/tag/v1.7.5".into(),
            ..UpstreamRelease::default()
        };
        let update = status_for(
            &descriptor,
            "incoai/splash",
            vec!["1.7.3".into(), "1.7.4".into()],
            Some(release.clone()),
            None,
            1.0,
            false,
        );
        assert_eq!(update.status, "update");
        assert_eq!(update.installed.as_deref(), Some("1.7.4"));

        let current = status_for(
            &descriptor,
            "incoai/splash",
            vec!["1.7.5".into()],
            Some(release),
            None,
            1.0,
            false,
        );
        assert_eq!(current.status, "current");

        let unavailable = status_for(
            &descriptor,
            "incoai/splash",
            vec![],
            None,
            Some("offline".into()),
            1.0,
            false,
        );
        assert_eq!(unavailable.status, "unavailable");
        assert_eq!(unavailable.error.as_deref(), Some("offline"));
    }

    #[tokio::test]
    async fn fetches_release_from_the_rest_api_when_atom_is_missing() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = vec![0u8; 4096];
                let count = socket.read(&mut request).await.unwrap();
                let text = String::from_utf8_lossy(&request[..count]);
                let (status, body) = if text.contains("releases.atom") {
                    ("404 Not Found", "")
                } else {
                    (
                        "200 OK",
                        r#"[{"tag_name":"v1.4.10","name":"1.4.10","html_url":"https://example/1.4.10","prerelease":false}]"#,
                    )
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let dir =
            std::env::temp_dir().join(format!("flashcat-upstream-test-{}", uuid::Uuid::new_v4()));
        let paths = Paths {
            home: dir.clone(),
            support: dir.join("support"),
            logs: dir.join("logs"),
        };
        let checker = UpstreamChecker::new(&paths);
        let release = checker
            .fetch_with_bases(
                "acme/engine",
                &format!("http://{address}"),
                &format!("http://{address}"),
            )
            .await
            .unwrap();
        assert_eq!(release.version, "1.4.10");
        server.await.unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cached_rows_are_served_while_stale_refresh_runs_in_background() {
        let catalog = crate::engine::descriptor::catalog();
        let first = catalog[0].clone();
        let release = UpstreamRelease {
            version: "1.4.10".into(),
            tag: "v1.4.10".into(),
            page_url: "https://example.com/1.4.10".into(),
            ..UpstreamRelease::default()
        };
        let entry = CacheEntry {
            release: Some(release.clone()),
            checked_at: 100.0,
            error: None,
        };

        let mut fresh = BTreeMap::new();
        for engine in &catalog {
            fresh.insert(repository_for(engine), entry.clone());
        }
        let now = 100.0 + CACHE_SECONDS - 1.0;
        let (rows, stale) = cached_statuses_from(&fresh, now, |engine| {
            if engine.id == first.id {
                vec!["1.4.9".into()]
            } else {
                Vec::new()
            }
        });
        assert_eq!(rows.len(), catalog.len());
        assert!(!stale);
        assert!(rows.iter().all(|row| row.cached));
        let first_row = rows
            .iter()
            .find(|row| row.engine == first.id)
            .expect("cached row");
        assert_eq!(first_row.status, "update");
        assert_eq!(
            first_row.latest.as_ref().map(|row| row.version.as_str()),
            Some("1.4.10")
        );

        let now = 100.0 + CACHE_SECONDS + 1.0;
        let (rows, stale) = cached_statuses_from(&fresh, now, |_| Vec::new());
        assert_eq!(rows.len(), catalog.len());
        assert!(stale);
        assert_eq!(
            rows[0].latest.as_ref().map(|row| row.version.as_str()),
            Some("1.4.10")
        );

        let mut partial = BTreeMap::new();
        partial.insert(repository_for(&first), entry);
        let (rows, stale) = cached_statuses_from(&partial, 100.0, |_| Vec::new());
        assert_eq!(rows.len(), 1);
        assert!(stale);
    }

    #[test]
    fn cache_survives_restart_without_losing_release() {
        let dir =
            std::env::temp_dir().join(format!("flashcat-upstream-cache-{}", uuid::Uuid::new_v4()));
        let paths = Paths {
            home: dir.clone(),
            support: dir.join("support"),
            logs: dir.join("logs"),
        };
        let release = UpstreamRelease {
            version: "1.4.10".into(),
            tag: "v1.4.10".into(),
            page_url: "https://example.com/1.4.10".into(),
            ..UpstreamRelease::default()
        };
        {
            let checker = UpstreamChecker::new(&paths);
            let mut cache = checker.cache.lock();
            cache.insert(
                "acme/engine".into(),
                CacheEntry {
                    release: Some(release),
                    checked_at: 123.0,
                    error: None,
                },
            );
            checker.save_cache(&cache);
        }
        let checker = UpstreamChecker::new(&paths);
        let cache = checker.cache.lock();
        let entry = cache.get("acme/engine").expect("cache entry");
        assert_eq!(
            entry
                .release
                .as_ref()
                .map(|release| release.version.as_str()),
            Some("1.4.10")
        );
        assert_eq!(entry.checked_at, 123.0);
        drop(cache);
        let _ = std::fs::remove_dir_all(dir);
    }
}
