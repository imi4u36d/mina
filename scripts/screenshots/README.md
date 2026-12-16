# 代码渲染截图

把应用界面从真实代码渲染成图片，供 README 与发布材料使用；
不再手动 `screencapture` 窗口。

```bash
npm run build                              # 先出 dist/
node scripts/screenshots/render.mjs         # → shots/app/*.png（@2x）
node scripts/screenshots/render.mjs --only chat,settings
node scripts/screenshots/render.mjs --out /tmp/shots --scale 1
```

| 文件 | 作用 |
| --- | --- |
| `render.mjs` | 起 `dist/` 静态服务 + Playwright 渲染 + 收集控制台错误 |
| `mock-bridge.js` | 浏览器里的 `window.__TAURI_INTERNALS__` 替身与红绿灯装饰 |
| `fixtures.mjs` | 演示数据：AppSnapshot / 吞吐，字段形状同 `src/lib/types.ts` |

界面改版后：页面读到 fixtures 没有的字段时补 `fixtures.mjs`；mock 桥报
`unhandled command` 时补路由。出图写入 `shots/app/`，供 README 与发布材料使用。
发布流程见仓库根 `docs/release.md`。