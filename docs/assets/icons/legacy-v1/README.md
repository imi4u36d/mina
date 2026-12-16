# 初代应用图标存档（Legacy App Icon v1）

本目录完整备份 MINA 在旧版 Electron 阶段使用的初代「橙色 `M✦`」应用图标。
MINA 切换到 Tauri 架构和官方拟人形象「米娜娘」紫罗兰大头贴后，旧图标原样留存在此，
仅作历史存档。

## 存档文件清单

| 文件名 | 规格 | SHA-256 |
| --- | --- | --- |
| `mina-1024.png` | `1024×1024` PNG 源母版（`icon-src/mina-1024.png`） | `9a92d2add3cdad15154e214fb713f279c06187061dcbb410bd11cb634a8239da` |
| `app-icon.png` | `512×512` PNG（`src/assets/app-icon.png`） | `915e676ebc59269d77cc949e7acc91d1e5fa593fc90c02c37d3d4bb65259b58f` |
| `icon.png` | `512×512` PNG（`src-tauri/icons/icon.png`） | `89e81e295037f814eb350576e59fc5da5147942ea333bbce252f1958931b7ed7` |
| `128x128@2x.png` | `256×256` PNG | `98019d40072f71bd99c4d67c859632a6b7d2f08a23a506d64c66bc7966470248` |
| `128x128.png` | `128×128` PNG | `512b9e677646327d27c25a967b44b5c82f601b1cc98814ac30abe976e9279505` |
| `64x64.png` | `64×64` PNG | `b8d9f213fa9f32719d886abc0616e25beaa5e1a61b34816b99a563a1d6f0d0fc` |
| `32x32.png` | `32×32` PNG | `f02f12f12c12bf2744ed70420414ea3e9589faa0b5ac7d110c456972d3022ac9` |
| `icon.icns` | macOS `.icns` 图标包 | `f1f9f54a4f9eea8805916d411e3d0b5797e17f006e955c7fdff58c340f8d9af4` |
| `icon.ico` | Windows `.ico` 多分辨率图标（16 / 24 / 32 / 48 / 64 / 256） | `3e4b836d42f33fa862b0a1b04a8b88f325694fb35671b8aa8100682b15b8893a` |

## 一键恢复旧版图标

如需回滚到初代「橙色 `M✦`」全套图标，在仓库根目录执行：

```bash
cp docs/assets/icons/legacy-v1/mina-1024.png icon-src/mina-1024.png
cp docs/assets/icons/legacy-v1/app-icon.png src/assets/app-icon.png
npm run tauri -- icon icon-src/mina-1024.png
```

恢复前请先按正常流程备份当前 `src-tauri/icons/`；该命令会重新生成整套 Tauri 图标。
