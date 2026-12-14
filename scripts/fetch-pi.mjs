#!/usr/bin/env node
import crypto from "node:crypto";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, "..");
const destDir = path.join(rootDir, "src-tauri", "resources", "pi");
const metaPath = path.join(destDir, ".mina-pi-meta.json");

const REPO = "earendil-works/pi";
const force = process.argv.includes("--force");
const requestedVersion = (process.env.PI_VERSION || "").trim();

function assetForTarget(platform, arch) {
  if (platform === "darwin" && arch === "arm64") return "pi-darwin-arm64.tar.gz";
  if (platform === "darwin" && arch === "x64") return "pi-darwin-x64.tar.gz";
  if (platform === "linux" && arch === "arm64") return "pi-linux-arm64.tar.gz";
  if (platform === "linux" && arch === "x64") return "pi-linux-x64.tar.gz";
  if (platform === "win32" && arch === "x64") return "pi-windows-x64.zip";
  if (platform === "win32" && arch === "arm64") return "pi-windows-arm64.zip";
  throw new Error(`Unsupported platform/arch: ${platform}/${arch}`);
}

const platform = process.platform;
const arch = process.arch;
const assetName = assetForTarget(platform, arch);
const exeName = platform === "win32" ? "pi.exe" : "pi";
const binPath = path.join(destDir, exeName);

function readExistingMeta() {
  try {
    return JSON.parse(fs.readFileSync(metaPath, "utf8"));
  } catch {
    return null;
  }
}

if (!force && fs.existsSync(binPath)) {
  const existing = readExistingMeta();
  if (
    existing &&
    existing.platform === platform &&
    existing.arch === arch &&
    (!requestedVersion || existing.version === requestedVersion)
  ) {
    console.log(`[fetch-pi] Bundled pi ${existing.version} (${platform}/${arch}) already present.`);
    process.exit(0);
  }
}

function githubHeaders() {
  const headers = {
    Accept: "application/vnd.github+json",
    "User-Agent": "mina-fetch-pi",
  };
  if (process.env.GITHUB_TOKEN) {
    headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`;
  }
  return headers;
}

async function fetchJson(url) {
  const res = await fetch(url, { headers: githubHeaders() });
  if (!res.ok) {
    const body = await res.text().catch(() => "");
    throw new Error(`HTTP ${res.status} fetching ${url}: ${body.slice(0, 300)}`);
  }
  return res.json();
}

async function downloadBuffer(url) {
  const res = await fetch(url, {
    headers: { "User-Agent": "mina-fetch-pi" },
    redirect: "follow",
  });
  if (!res.ok) {
    throw new Error(`HTTP ${res.status} downloading ${url}`);
  }
  const ab = await res.arrayBuffer();
  return Buffer.from(ab);
}

function parseSha256Sums(text, targetAsset) {
  for (const line of text.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const match = /^([a-fA-F0-9]{64})\s+\*?(.+)$/.exec(trimmed);
    if (match && match[2].trim() === targetAsset) {
      return match[1].toLowerCase();
    }
  }
  return null;
}

function clearDirPreservingGitkeep(dir) {
  if (!fs.existsSync(dir)) return;
  for (const entry of fs.readdirSync(dir)) {
    if (entry === ".gitkeep") continue;
    fs.rmSync(path.join(dir, entry), { recursive: true, force: true });
  }
}

function moveAll(srcDir, targetDir) {
  fs.mkdirSync(targetDir, { recursive: true });
  for (const entry of fs.readdirSync(srcDir)) {
    const from = path.join(srcDir, entry);
    const to = path.join(targetDir, entry);
    fs.rmSync(to, { recursive: true, force: true });
    fs.renameSync(from, to);
  }
}

async function main() {
  const releaseUrl = requestedVersion
    ? `https://api.github.com/repos/${REPO}/releases/tags/${encodeURIComponent(requestedVersion)}`
    : `https://api.github.com/repos/${REPO}/releases/latest`;

  console.log(`[fetch-pi] Checking ${REPO} release (${requestedVersion || "latest"})...`);
  const release = await fetchJson(releaseUrl);
  const version = release.tag_name || requestedVersion || "unknown";

  if (!force && fs.existsSync(binPath)) {
    const existing = readExistingMeta();
    if (existing?.version === version && existing?.platform === platform && existing?.arch === arch) {
      console.log(`[fetch-pi] Bundled pi ${version} already up to date.`);
      return;
    }
  }

  const assets = Array.isArray(release.assets) ? release.assets : [];
  const targetAsset = assets.find((a) => a.name === assetName);
  if (!targetAsset) {
    throw new Error(
      `Release ${version} does not contain asset ${assetName}. Available: ${assets.map((a) => a.name).join(", ")}`
    );
  }

  console.log(`[fetch-pi] Downloading ${assetName} (${version})...`);
  const archiveBuf = await downloadBuffer(targetAsset.browser_download_url);
  const actualSha = crypto.createHash("sha256").update(archiveBuf).digest("hex").toLowerCase();

  const sumsAsset = assets.find((a) => a.name === "SHA256SUMS" || a.name === "SHA256SUMS.txt");
  if (sumsAsset) {
    const sumsBuf = await downloadBuffer(sumsAsset.browser_download_url);
    const expectedSha = parseSha256Sums(sumsBuf.toString("utf8"), assetName);
    if (expectedSha && expectedSha !== actualSha) {
      throw new Error(`SHA-256 mismatch for ${assetName}: expected ${expectedSha}, got ${actualSha}`);
    }
    if (expectedSha) {
      console.log(`[fetch-pi] SHA-256 verified (${actualSha.slice(0, 12)}...).`);
    }
  }

  const tmpDir = fs.mkdtempSync(path.join(rootDir, ".tmp-pi-"));
  try {
    const archivePath = path.join(tmpDir, assetName);
    const extractDir = path.join(tmpDir, "extract");
    fs.writeFileSync(archivePath, archiveBuf);
    fs.mkdirSync(extractDir, { recursive: true });

    if (assetName.endsWith(".tar.gz")) {
      execFileSync("tar", ["-xzf", archivePath, "-C", extractDir], { stdio: "inherit" });
    } else if (assetName.endsWith(".zip")) {
      execFileSync(
        "powershell",
        [
          "-NoProfile",
          "-Command",
          `Expand-Archive -LiteralPath '${archivePath.replace(/'/g, "''")}' -DestinationPath '${extractDir.replace(/'/g, "''")}' -Force`,
        ],
        { stdio: "inherit" }
      );
    } else {
      throw new Error(`Unsupported archive format: ${assetName}`);
    }

    const topEntries = fs.readdirSync(extractDir).filter((name) => !name.startsWith("._"));
    let payloadDir = extractDir;
    if (topEntries.length === 1) {
      const candidate = path.join(extractDir, topEntries[0]);
      if (fs.statSync(candidate).isDirectory()) {
        payloadDir = candidate;
      }
    }

    fs.mkdirSync(destDir, { recursive: true });
    clearDirPreservingGitkeep(destDir);
    moveAll(payloadDir, destDir);

    if (!fs.existsSync(binPath)) {
      throw new Error(`Extracted archive did not contain ${exeName} in ${destDir}`);
    }
    if (platform !== "win32") {
      fs.chmodSync(binPath, 0o755);
    }

    const meta = {
      version,
      platform,
      arch,
      asset: assetName,
      sha256: actualSha,
      fetchedAt: new Date().toISOString(),
    };
    fs.writeFileSync(metaPath, JSON.stringify(meta, null, 2) + "\n");
    console.log(`[fetch-pi] Installed bundled pi ${version} to ${destDir}`);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(`[fetch-pi] Failed: ${err.message}`);
  process.exit(1);
});
