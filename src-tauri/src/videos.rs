// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Video generation for engines that expose `/v1/video/generations`.
//!
//! mlx-serve answers with SSE progress events and a final JSON payload of raw
//! `rgb8` frames plus an optional PCM track. The payload is muxed into an H.264
//! MP4 so the chat bubble and gallery can play it with the system decoder.
//! A server that already returns MP4 bytes is passed through unchanged.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use futures_util::StreamExt;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::state::AppState;

const DEFAULT_WIDTH: u32 = 768;
const DEFAULT_HEIGHT: u32 = 512;
const DEFAULT_FRAMES: u32 = 49;
const DEFAULT_STEPS: u32 = 20;
const MAX_PROVIDER_VIDEO_BYTES: usize = 768 * 1024 * 1024;

pub struct GeneratedVideo {
    pub path: String,
    pub note: String,
}

struct Frames {
    rgb: Vec<u8>,
    width: u32,
    height: u32,
    fps: u32,
    frames: u32,
    audio: Option<Audio>,
}

struct Audio {
    pcm: Vec<u8>,
    sample_rate: u32,
    channels: u32,
}

pub async fn generate(
    state: &Arc<AppState>,
    engine: &str,
    model: &str,
    prompt: &str,
    thread_id: &str,
    turn_id: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedVideo, String> {
    if engine.starts_with("provider:") {
        return generate_with_provider(state, engine, model, prompt, thread_id, turn_id, cancel)
            .await;
    }
    phase(state, thread_id, turn_id, "准备视频模型");
    let view = state.runtime.prepare_model(state, engine, model).await?;
    let port = view.port.ok_or_else(|| "引擎没有可用端口".to_string())?;
    let meter = state.meter.start(engine, model, "video", "MINA", None);
    let result = request(state, port, model, prompt, thread_id, turn_id, cancel).await;
    match result {
        Ok(video) => {
            let _ = state.meter.finish(&meter, 0, 0, 0, None, None);
            Ok(video)
        }
        Err(error) => {
            let _ = state
                .meter
                .finish(&meter, 0, 0, 0, None, Some(error.clone()));
            Err(error)
        }
    }
}

async fn generate_with_provider(
    state: &Arc<AppState>,
    engine: &str,
    model: &str,
    prompt: &str,
    thread_id: &str,
    turn_id: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedVideo, String> {
    let provider_id = engine
        .strip_prefix("provider:")
        .filter(|id| !id.is_empty())
        .ok_or_else(|| format!("无效的提供商引擎：{engine}"))?;
    let hint = format!("provider:{provider_id}/{model}");
    let provider = state.providers.resolve_media("video", Some(&hint))?;
    phase(state, thread_id, turn_id, "正在生成视频");
    let meter = state.meter.start(engine, model, "video", "MINA", None);
    let result = request_provider(state, &provider, prompt, thread_id, turn_id, cancel).await;
    match result {
        Ok(video) => {
            let _ = state.meter.finish(&meter, 0, 0, 0, None, None);
            Ok(video)
        }
        Err(error) => {
            let _ = state
                .meter
                .finish(&meter, 0, 0, 0, None, Some(error.clone()));
            Err(error)
        }
    }
}

async fn request_provider(
    state: &Arc<AppState>,
    provider: &crate::providers::ResolvedMedia,
    prompt: &str,
    thread_id: &str,
    turn_id: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedVideo, String> {
    let response = crate::providers::send_video_request(
        &state.http,
        provider,
        prompt,
        DEFAULT_WIDTH,
        DEFAULT_HEIGHT,
        DEFAULT_FRAMES,
        DEFAULT_STEPS,
        cancel,
    )
    .await?;
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.starts_with("video/") || content_type.contains("octet-stream") {
        let bytes = read_limited_bytes(response, cancel).await?;
        return save_mp4(state, bytes, "视频提供商直接返回 MP4");
    }
    if content_type.contains("application/json") || content_type.contains("+json") {
        let bytes = read_limited_bytes(response, cancel).await?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|error| format!("视频提供商响应不是有效 JSON：{error}"))?;
        return handle_provider_payload(state, provider, &value, thread_id, turn_id, cancel)
            .await?
            .ok_or_else(|| "视频提供商没有返回视频数据".to_string());
    }
    consume_provider_stream(state, provider, response, thread_id, turn_id, cancel).await
}

async fn consume_provider_stream(
    state: &Arc<AppState>,
    provider: &crate::providers::ResolvedMedia,
    response: reqwest::Response,
    thread_id: &str,
    turn_id: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedVideo, String> {
    let mut stream = response.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();
    while buffer.len() < 8 {
        let chunk = tokio::select! {
            _ = cancel.cancelled() => return Err("已取消".into()),
            chunk = stream.next() => chunk,
        };
        let Some(chunk) = chunk else {
            break;
        };
        let chunk = chunk.map_err(|error| {
            format!("读取视频流失败：{}", crate::providers::error_chain(&error))
        })?;
        if buffer.len().saturating_add(chunk.len()) > MAX_PROVIDER_VIDEO_BYTES {
            return Err("视频数据超过 768 MB 上限".into());
        }
        buffer.extend_from_slice(&chunk);
    }
    if buffer.len() >= 8 && &buffer[4..8] == b"ftyp" {
        while let Some(chunk) = tokio::select! {
            _ = cancel.cancelled() => return Err("已取消".into()),
            chunk = stream.next() => chunk,
        } {
            let chunk = chunk.map_err(|error| {
                format!("读取视频流失败：{}", crate::providers::error_chain(&error))
            })?;
            if buffer.len().saturating_add(chunk.len()) > MAX_PROVIDER_VIDEO_BYTES {
                return Err("视频数据超过 768 MB 上限".into());
            }
            buffer.extend_from_slice(&chunk);
        }
        return save_mp4(state, buffer, "视频提供商直接返回 MP4");
    }

    let mut raw_lines: Vec<String> = Vec::new();
    let mut saw_event = false;
    loop {
        let mut complete_lines = Vec::new();
        while let Some(position) = buffer.iter().position(|byte| *byte == b'\n') {
            let mut line = buffer.drain(..=position).collect::<Vec<_>>();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            complete_lines.push(String::from_utf8_lossy(&line).to_string());
        }
        for line in complete_lines {
            if let Some(video) = handle_provider_line(
                state,
                provider,
                &line,
                &mut raw_lines,
                &mut saw_event,
                thread_id,
                turn_id,
                cancel,
            )
            .await?
            {
                return Ok(video);
            }
        }
        let next = tokio::select! {
            _ = cancel.cancelled() => return Err("已取消".into()),
            chunk = stream.next() => chunk,
        };
        let Some(chunk) = next else {
            break;
        };
        let chunk = chunk.map_err(|error| {
            format!("读取视频流失败：{}", crate::providers::error_chain(&error))
        })?;
        if buffer.len().saturating_add(chunk.len()) > MAX_PROVIDER_VIDEO_BYTES {
            return Err("视频数据超过 768 MB 上限".into());
        }
        buffer.extend_from_slice(&chunk);
    }
    if !buffer.is_empty() {
        let tail = String::from_utf8_lossy(&buffer).to_string();
        if let Some(video) = handle_provider_line(
            state,
            provider,
            &tail,
            &mut raw_lines,
            &mut saw_event,
            thread_id,
            turn_id,
            cancel,
        )
        .await?
        {
            return Ok(video);
        }
    }
    if !saw_event && !raw_lines.is_empty() {
        let text = raw_lines.join("\n");
        if let Ok(value) = serde_json::from_str::<Value>(&text) {
            if let Some(video) =
                handle_provider_payload(state, provider, &value, thread_id, turn_id, cancel).await?
            {
                return Ok(video);
            }
        }
    }
    Err("视频提供商没有返回视频数据".into())
}

#[allow(clippy::too_many_arguments)]
async fn handle_provider_line(
    state: &Arc<AppState>,
    provider: &crate::providers::ResolvedMedia,
    line: &str,
    raw_lines: &mut Vec<String>,
    saw_event: &mut bool,
    thread_id: &str,
    turn_id: &str,
    cancel: &CancellationToken,
) -> Result<Option<GeneratedVideo>, String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let payload = if let Some(payload) = trimmed.strip_prefix("data:") {
        *saw_event = true;
        let payload = payload.trim();
        if payload.is_empty() || payload == "[DONE]" {
            return Ok(None);
        }
        payload
    } else if trimmed.starts_with(':')
        || trimmed.starts_with("event:")
        || trimmed.starts_with("id:")
        || trimmed.starts_with("retry:")
    {
        return Ok(None);
    } else {
        raw_lines.push(trimmed.to_string());
        return Ok(None);
    };
    let Ok(value) = serde_json::from_str::<Value>(payload) else {
        return Ok(None);
    };
    handle_provider_payload(state, provider, &value, thread_id, turn_id, cancel).await
}

async fn handle_provider_payload(
    state: &Arc<AppState>,
    provider: &crate::providers::ResolvedMedia,
    value: &Value,
    thread_id: &str,
    turn_id: &str,
    cancel: &CancellationToken,
) -> Result<Option<GeneratedVideo>, String> {
    if let Some(items) = value.as_array() {
        for item in items {
            if let Some(video) = Box::pin(handle_provider_payload(
                state, provider, item, thread_id, turn_id, cancel,
            ))
            .await?
            {
                return Ok(Some(video));
            }
        }
        return Ok(None);
    }
    let kind = value
        .get("type")
        .or_else(|| value.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    if kind == "progress" || kind == "processing" || kind == "queued" || kind == "running" {
        phase(state, thread_id, turn_id, &progress_text(value));
        return Ok(None);
    }
    if matches!(kind.as_str(), "error" | "failed" | "cancelled") {
        let message = value
            .get("message")
            .or_else(|| value.pointer("/error/message"))
            .and_then(Value::as_str)
            .unwrap_or("视频生成失败");
        return Err(message.to_string());
    }
    if let Some(frames) = parse_frames(value)? {
        return finish(state, frames, thread_id, turn_id, cancel)
            .await
            .map(Some);
    }
    if let Some(mp4) = parse_mp4(value)? {
        return save_mp4(state, mp4, "视频提供商返回 MP4").map(Some);
    }
    if let Some(url) = extract_video_url(value) {
        if let Some(bytes) = decode_video_data_url(&url)? {
            return save_mp4(state, bytes, "视频提供商返回 MP4").map(Some);
        }
        let bytes = download_provider_video(&state.http, provider, &url, cancel).await?;
        return save_mp4(state, bytes, "视频提供商返回 MP4").map(Some);
    }
    if let Some(message) = value.get("message").and_then(Value::as_str) {
        if !message.trim().is_empty() {
            return Err(message.to_string());
        }
    }
    Ok(None)
}

fn extract_video_url(value: &Value) -> Option<String> {
    for key in [
        "url",
        "video_url",
        "videoUrl",
        "output_url",
        "outputUrl",
        "video",
    ] {
        if let Some(url) = value.get(key).and_then(Value::as_str) {
            let url = url.trim();
            if !url.is_empty() {
                return Some(url.to_string());
            }
        }
    }
    for key in ["data", "result", "output"] {
        if let Some(child) = value.get(key) {
            if let Some(url) = child.as_str().map(str::trim).filter(|url| !url.is_empty()) {
                return Some(url.to_string());
            }
            if let Some(url) = child
                .as_array()
                .and_then(|rows| rows.first())
                .and_then(extract_video_url)
            {
                return Some(url);
            }
            if child.is_object() {
                if let Some(url) = extract_video_url(child) {
                    return Some(url);
                }
            }
        }
    }
    None
}

fn decode_video_data_url(url: &str) -> Result<Option<Vec<u8>>, String> {
    if !url.starts_with("data:") {
        return Ok(None);
    }
    let (meta, encoded) = url
        .split_once(',')
        .ok_or_else(|| "视频 data URL 无效".to_string())?;
    if !meta.to_ascii_lowercase().contains(";base64") {
        return Err("视频 data URL 必须使用 base64 编码".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| format!("视频 data URL 解码失败：{error}"))?;
    if bytes.len() > MAX_PROVIDER_VIDEO_BYTES {
        return Err("视频数据超过 768 MB 上限".into());
    }
    Ok(Some(bytes))
}

async fn download_provider_video(
    client: &reqwest::Client,
    provider: &crate::providers::ResolvedMedia,
    raw_url: &str,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, String> {
    let parsed = if let Ok(url) = url::Url::parse(raw_url) {
        url
    } else {
        let base = url::Url::parse(&format!("{}/", provider.base_url.trim_end_matches('/')))
            .map_err(|error| format!("视频提供商 Base URL 无效：{error}"))?;
        base.join(raw_url)
            .map_err(|error| format!("视频 URL 无效：{error}"))?
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("视频 URL 只支持 http 或 https".into());
    }
    let response = tokio::select! {
        _ = cancel.cancelled() => return Err("已取消".into()),
        result = client.get(parsed).timeout(Duration::from_secs(1800)).send() => {
            result.map_err(|error| format!("下载提供商视频失败：{}", crate::providers::error_chain(&error)))?
        }
    };
    let status = response.status();
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        return Err(format!(
            "下载视频返回 {}：{}",
            status.as_u16(),
            text.chars().take(400).collect::<String>()
        ));
    }
    read_limited_bytes(response, cancel).await
}

async fn read_limited_bytes(
    response: reqwest::Response,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, String> {
    if !matches!(response.url().scheme(), "http" | "https") {
        return Err("视频响应来自不支持的协议".into());
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_PROVIDER_VIDEO_BYTES as u64)
    {
        return Err("视频数据超过 768 MB 上限".into());
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    loop {
        let next = tokio::select! {
            _ = cancel.cancelled() => return Err("已取消".into()),
            chunk = stream.next() => chunk,
        };
        let Some(chunk) = next else {
            break;
        };
        let chunk = chunk.map_err(|error| {
            format!(
                "读取视频响应失败：{}",
                crate::providers::error_chain(&error)
            )
        })?;
        if bytes.len().saturating_add(chunk.len()) > MAX_PROVIDER_VIDEO_BYTES {
            return Err("视频数据超过 768 MB 上限".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err("视频响应为空".into());
    }
    Ok(bytes)
}

async fn request(
    state: &Arc<AppState>,
    port: u16,
    model: &str,
    prompt: &str,
    thread_id: &str,
    turn_id: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedVideo, String> {
    let body = json!({
        "model": model,
        "prompt": prompt,
        "width": DEFAULT_WIDTH,
        "height": DEFAULT_HEIGHT,
        "num_frames": DEFAULT_FRAMES,
        "steps": DEFAULT_STEPS,
        "stream": true,
    });
    let response = tokio::select! {
        _ = cancel.cancelled() => return Err("已取消".into()),
        result = state
            .http
            .post(format!("http://127.0.0.1:{port}/v1/video/generations"))
            .header("Accept", "text/event-stream")
            .json(&body)
            .timeout(Duration::from_secs(3600))
            .send() => result.map_err(|error| format!("请求视频引擎失败：{error}"))?
    };
    let status = response.status();
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        return Err(format!(
            "视频引擎返回 {}：{}",
            status.as_u16(),
            text.chars().take(400).collect::<String>()
        ));
    }

    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.starts_with("video/") {
        let bytes = response
            .bytes()
            .await
            .map_err(|error| error.to_string())?
            .to_vec();
        return save_mp4(state, bytes, "视频引擎直接返回 MP4");
    }

    let mut buffer = String::new();
    let mut raw_lines: Vec<String> = Vec::new();
    let mut saw_event = false;
    let mut stream = response.bytes_stream();
    loop {
        let chunk = tokio::select! {
            _ = cancel.cancelled() => return Err("已取消".into()),
            chunk = stream.next() => chunk,
        };
        let Some(chunk) = chunk else { break };
        let chunk = chunk.map_err(|error| format!("读取视频流失败：{error}"))?;
        buffer.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(index) = buffer.find('\n') {
            let line = buffer[..index].trim_end_matches('\r').to_string();
            buffer.drain(..=index);
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some(payload) = trimmed.strip_prefix("data:") else {
                raw_lines.push(trimmed.to_string());
                continue;
            };
            saw_event = true;
            let payload = payload.trim();
            if payload.is_empty() || payload == "[DONE]" {
                continue;
            }
            let value: Value = match serde_json::from_str(payload) {
                Ok(value) => value,
                Err(_) => continue,
            };
            match value
                .get("type")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase)
            {
                Some(kind) if kind == "progress" => {
                    phase(state, thread_id, turn_id, &progress_text(&value));
                }
                Some(kind) if kind == "error" => {
                    let message = value
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("视频生成失败");
                    return Err(message.to_string());
                }
                _ => {
                    if let Some(frames) = parse_frames(&value)? {
                        return finish(state, frames, thread_id, turn_id, cancel).await;
                    }
                    if let Some(mp4) = parse_mp4(&value)? {
                        return save_mp4(state, mp4, "视频引擎返回 MP4");
                    }
                }
            }
        }
    }
    if !saw_event && !raw_lines.is_empty() {
        let text = raw_lines.join("\n");
        if let Ok(value) = serde_json::from_str::<Value>(&text) {
            if let Some(frames) = parse_frames(&value)? {
                return finish(state, frames, thread_id, turn_id, cancel).await;
            }
            if let Some(mp4) = parse_mp4(&value)? {
                return save_mp4(state, mp4, "视频引擎返回 MP4");
            }
            if let Some(message) = value.get("message").and_then(Value::as_str) {
                return Err(message.to_string());
            }
        }
    }
    if !buffer.trim().is_empty() {
        if let Ok(value) = serde_json::from_str::<Value>(buffer.trim()) {
            if let Some(frames) = parse_frames(&value)? {
                return finish(state, frames, thread_id, turn_id, cancel).await;
            }
        }
    }
    Err("引擎没有返回视频数据".into())
}

fn phase(state: &Arc<AppState>, thread_id: &str, turn_id: &str, text: &str) {
    state.emit(
        "chat://phase",
        json!({"threadId": thread_id, "turnId": turn_id, "phase": text}),
    );
}

fn progress_text(value: &Value) -> String {
    let stage = value.get("stage").and_then(Value::as_str).unwrap_or("采样");
    let stage_lower = stage.to_ascii_lowercase();
    let stage = match stage_lower.as_str() {
        "denoise" | "sample" | "sampling" => "去噪",
        "encode" | "text_encoder" => "读提示词",
        "decode" | "vae" | "vae_decode" => "解码视频",
        "audio" => "生成音轨",
        "load" => "加载模型",
        other => other,
    };
    match (
        value.get("step").and_then(Value::as_u64),
        value.get("total").and_then(Value::as_u64),
    ) {
        (Some(step), Some(total)) if total > 0 => format!("视频 · {stage} {step}/{total}"),
        _ => format!("视频 · {stage}"),
    }
}

fn int(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(|value| {
        value
            .as_u64()
            .or_else(|| {
                value
                    .as_i64()
                    .filter(|number| *number >= 0)
                    .map(|number| number as u64)
            })
            .or_else(|| {
                value
                    .as_f64()
                    .filter(|number| *number >= 0.0)
                    .map(|number| number as u64)
            })
            .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
    })
}

fn parse_frames(value: &Value) -> Result<Option<Frames>, String> {
    if value
        .get("format")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
        != Some("rgb8".into())
    {
        return Ok(None);
    }
    let frames = int(value, "frames").ok_or_else(|| "视频缺少 frames".to_string())? as u32;
    let width = int(value, "width").ok_or_else(|| "视频缺少 width".to_string())? as u32;
    let height = int(value, "height").ok_or_else(|| "视频缺少 height".to_string())? as u32;
    if frames == 0 || frames > 10_000 || width == 0 || height == 0 || width > 4096 || height > 4096
    {
        return Err("视频帧或尺寸无效".into());
    }
    let expected = frames as usize * height as usize * width as usize * 3;
    if expected > 768 * 1024 * 1024 {
        return Err("视频帧数据超过 768 MB 上限".into());
    }
    let encoded = value
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| "视频缺少 data".to_string())?;
    let rgb = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| format!("视频帧解码失败：{error}"))?;
    if rgb.len() != expected {
        return Err(format!(
            "视频帧长度不符：期望 {expected}，实际 {}",
            rgb.len()
        ));
    }
    let fps = int(value, "fps").unwrap_or(24).clamp(1, 120) as u32;
    let audio = parse_audio(value);
    Ok(Some(Frames {
        rgb,
        width,
        height,
        fps,
        frames,
        audio,
    }))
}

fn parse_audio(value: &Value) -> Option<Audio> {
    let encoded = value.get("audio_data").and_then(Value::as_str)?;
    let pcm = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    if pcm.is_empty() || pcm.len() > 64 * 1024 * 1024 {
        return None;
    }
    let format = value
        .get("audio_format")
        .and_then(Value::as_str)
        .unwrap_or("pcm_s16le")
        .to_ascii_lowercase();
    if format != "pcm_s16le" {
        return None;
    }
    let sample_rate = int(value, "audio_sample_rate")? as u32;
    let channels = int(value, "audio_channels")? as u32;
    if sample_rate == 0 || sample_rate > 192_000 || channels == 0 || channels > 2 {
        return None;
    }
    if pcm.len() % (channels as usize * 2) != 0 {
        return None;
    }
    Some(Audio {
        pcm,
        sample_rate,
        channels,
    })
}

fn parse_mp4(value: &Value) -> Result<Option<Vec<u8>>, String> {
    for key in ["video", "video_base64", "mp4", "mp4_base64", "b64_json"] {
        if let Some(encoded) = value.get(key).and_then(Value::as_str) {
            if encoded.starts_with("http://")
                || encoded.starts_with("https://")
                || encoded.starts_with("data:")
            {
                continue;
            }
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(encoded) else {
                continue;
            };
            if bytes.len() > 8 && &bytes[4..8] == b"ftyp" {
                return Ok(Some(bytes));
            }
        }
    }
    for key in ["data", "result", "output"] {
        let Some(child) = value.get(key) else {
            continue;
        };
        if let Some(mp4) = parse_mp4(child)? {
            return Ok(Some(mp4));
        }
        if let Some(rows) = child.as_array() {
            for row in rows {
                if let Some(mp4) = parse_mp4(row)? {
                    return Ok(Some(mp4));
                }
            }
        }
    }
    Ok(None)
}

async fn finish(
    state: &Arc<AppState>,
    frames: Frames,
    thread_id: &str,
    turn_id: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedVideo, String> {
    phase(state, thread_id, turn_id, "正在封装 MP4");
    if frames.width % 2 != 0 || frames.height % 2 != 0 {
        return Err(format!(
            "视频尺寸需要是偶数：{}×{}",
            frames.width, frames.height
        ));
    }
    let directory = state.paths.support.join("videos");
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let output = directory.join(format!("{}.mp4", uuid::Uuid::new_v4().simple()));
    let temp = directory.join(format!(".{}.rgb", uuid::Uuid::new_v4().simple()));
    std::fs::write(&temp, &frames.rgb).map_err(|error| error.to_string())?;
    let audio_temp = frames.audio.as_ref().map(|audio| {
        let path = directory.join(format!(".{}.pcm", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::write(&path, &audio.pcm);
        path
    });
    let mut command = if let Some(muxer) = muxer_path() {
        // The bundled AVFoundation sidecar needs no external dependency.
        let mut command = std::process::Command::new(muxer);
        command
            .arg(&temp)
            .arg(&output)
            .arg(frames.width.to_string())
            .arg(frames.height.to_string())
            .arg(frames.fps.to_string())
            .arg(frames.frames.to_string());
        if let (Some(audio), Some(path)) = (frames.audio.as_ref(), audio_temp.as_ref()) {
            command
                .arg(path)
                .arg(audio.sample_rate.to_string())
                .arg(audio.channels.to_string());
        }
        command
    } else {
        let ffmpeg = ffmpeg_path().ok_or_else(|| {
            "视频封装器不可用：重新构建桌面端以生成 video-mux，或安装 ffmpeg（brew install ffmpeg）"
                .to_string()
        })?;
        let mut command = std::process::Command::new(ffmpeg);
        command
            .arg("-y")
            .arg("-loglevel")
            .arg("error")
            .arg("-f")
            .arg("rawvideo")
            .arg("-pix_fmt")
            .arg("rgb24")
            .arg("-s")
            .arg(format!("{}x{}", frames.width, frames.height))
            .arg("-r")
            .arg(frames.fps.to_string())
            .arg("-i")
            .arg(&temp);
        if let (Some(audio), Some(path)) = (frames.audio.as_ref(), audio_temp.as_ref()) {
            command
                .arg("-f")
                .arg("s16le")
                .arg("-ar")
                .arg(audio.sample_rate.to_string())
                .arg("-ac")
                .arg(audio.channels.to_string())
                .arg("-i")
                .arg(path);
        }
        command
            .arg("-c:v")
            .arg("libx264")
            .arg("-preset")
            .arg("medium")
            .arg("-crf")
            .arg("18")
            .arg("-pix_fmt")
            .arg("yuv420p");
        if frames.audio.is_some() {
            command.arg("-c:a").arg("aac").arg("-shortest");
        }
        command.arg("-movflags").arg("+faststart").arg(&output);
        command
    };
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _ = cancel;
        command.output()
    })
    .await
    .map_err(|error| error.to_string())?;
    let _ = std::fs::remove_file(&temp);
    if let Some(path) = audio_temp {
        let _ = std::fs::remove_file(path);
    }
    let output_process = result.map_err(|error| format!("启动视频封装器失败：{error}"))?;
    if !output_process.status.success() {
        let _ = std::fs::remove_file(&output);
        let stderr = String::from_utf8_lossy(&output_process.stderr);
        return Err(format!(
            "MP4 封装失败：{}",
            stderr.lines().rev().take(3).collect::<Vec<_>>().join(" · ")
        ));
    }
    let note = format!(
        "{}×{} · {} 帧 · {} fps",
        frames.width, frames.height, frames.frames, frames.fps
    );
    state.log_line("app", "info", &format!("视频已生成：{}", output.display()));
    // 抽首/中/尾三帧送视觉模型检查成人内容；命中则给 mp4 打标。
    let samples =
        crate::adult::sample_video_frames(&frames.rgb, frames.width, frames.height, frames.frames);
    crate::adult::spawn_classify_video(
        state,
        &output.display().to_string(),
        samples,
        frames.width,
        frames.height,
    );
    Ok(GeneratedVideo {
        path: output.display().to_string(),
        note,
    })
}

fn save_mp4(state: &Arc<AppState>, bytes: Vec<u8>, note: &str) -> Result<GeneratedVideo, String> {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return Err("视频数据不是有效的 MP4".into());
    }
    let directory = state.paths.support.join("videos");
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let output = directory.join(format!("{}.mp4", uuid::Uuid::new_v4().simple()));
    let mut file = std::fs::File::create(&output).map_err(|error| error.to_string())?;
    file.write_all(&bytes).map_err(|error| error.to_string())?;
    state.log_line("app", "info", &format!("视频已保存：{}", output.display()));
    // 提供商直接返回的 MP4 没有 rgb 帧：后台用 video-mux 抽帧送视觉模型检查。
    crate::adult::spawn_classify_video_file(state, &output.display().to_string());
    Ok(GeneratedVideo {
        path: output.display().to_string(),
        note: note.to_string(),
    })
}

pub(crate) fn muxer_path() -> Option<PathBuf> {
    if let Some(value) = crate::paths::env_var("VIDEO_MUX") {
        let path = PathBuf::from(value);
        if path.exists() {
            return Some(path);
        }
    }
    let exe = std::env::current_exe().ok()?;
    let directory = exe.parent()?;
    for name in ["video-mux", "video-mux-aarch64-apple-darwin"] {
        let path = directory.join(name);
        if path.exists() {
            return Some(path);
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for name in [
        "binaries/video-mux-aarch64-apple-darwin",
        "binaries/video-mux-arm64-apple-darwin",
    ] {
        let path = manifest.join(name);
        if path.exists() {
            return Some(path);
        }
    }
    None
}

fn ffmpeg_path() -> Option<PathBuf> {
    if let Some(value) = crate::paths::env_var("FFMPEG") {
        let path = PathBuf::from(value);
        if path.exists() {
            return Some(path);
        }
    }
    for candidate in ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"] {
        let path = PathBuf::from(candidate);
        if path.exists() {
            return Some(path);
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|directory| directory.join("ffmpeg"))
        .find(|candidate| candidate.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_payload_is_validated() {
        let rgb = vec![0u8; 2 * 2 * 2 * 3];
        let value = json!({
            "format": "rgb8",
            "frames": 2,
            "width": 2,
            "height": 2,
            "fps": 24,
            "data": base64::engine::general_purpose::STANDARD.encode(rgb),
        });
        let frames = parse_frames(&value).unwrap().unwrap();
        assert_eq!(frames.frames, 2);
        assert_eq!(frames.width, 2);
        assert_eq!(frames.fps, 24);
    }

    #[test]
    fn mismatched_rgb_length_is_rejected() {
        let value = json!({
            "format": "rgb8",
            "frames": 2,
            "width": 2,
            "height": 2,
            "data": base64::engine::general_purpose::STANDARD.encode(vec![0u8; 10]),
        });
        assert!(parse_frames(&value).is_err());
    }

    #[test]
    fn direct_mp4_is_detected() {
        let mut bytes = vec![0u8, 0, 0, 0];
        bytes.extend_from_slice(b"ftyp");
        bytes.extend_from_slice(b"isom");
        let value = json!({"video": base64::engine::general_purpose::STANDARD.encode(bytes)});
        assert!(parse_mp4(&value).unwrap().is_some());
    }

    #[test]
    fn provider_video_urls_and_data_urls_are_extracted() {
        assert_eq!(
            extract_video_url(&json!({
                "data": [{"videoUrl": "https://cdn.example.com/out.mp4"}]
            }))
            .as_deref(),
            Some("https://cdn.example.com/out.mp4")
        );
        assert_eq!(
            extract_video_url(&json!({"output": {"url": "/video/out.mp4"}})),
            Some("/video/out.mp4".into())
        );
        assert!(
            parse_mp4(&json!({"video": "https://cdn.example.com/out.mp4"}))
                .unwrap()
                .is_none()
        );
        assert!(parse_mp4(&json!({"video": "data:video/mp4;base64,AAAA"}))
            .unwrap()
            .is_none());

        let mut mp4 = vec![0u8, 0, 0, 0];
        mp4.extend_from_slice(b"ftypisom");
        let encoded = base64::engine::general_purpose::STANDARD.encode(&mp4);
        let decoded = decode_video_data_url(&format!("data:video/mp4;base64,{encoded}"))
            .unwrap()
            .unwrap();
        assert_eq!(decoded, mp4);
        assert!(decode_video_data_url("data:video/mp4,%00").is_err());
    }
}
