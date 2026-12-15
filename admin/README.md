# 博客管理后台（独立部署）

first-blog 的后台管理界面与内容 API，从 Astro 站点抽离为独立项目，部署在服务器上（前台在 EdgeOne）。

- 界面：Svelte 5（`AdminDashboard` / `WritingStudio` / `ContentManager` / `FriendsEditor`），Vite 构建，产物 `dist/` 以 `/admin/` 为基路径。
- API：`/api/writing/*`（内容管理，保存即向 Git 仓库提交，触发 EdgeOne 前台自动构建）与 `/api/friend-status`（友链状态只读）。实现与 Vercel / Cloudflare / EdgeOne 云函数共用同一套 `api/_lib` 契约（Web `Request`/`Response`）。
- 运行时：`server.mjs`（Node，监听 `127.0.0.1:8788`，nginx 反代 `/admin/` 与 `/api/`）。

## 目录

```
server.mjs            生产入口：静态 UI + /api/writing + /api/friend-status
api/                  Web 契约 API（_lib 为多平台共享实现）
  _lib/               writing-handler / content-management / cnb-store / login-limiter ...
  writing/[[...path]].js    Vercel 风格入口（参考实现）
  friend-status.js                Vercel 风格入口（参考实现）
src/                  管理界面源码（Svelte 5 + Tailwind v4）
  pages/  utils/  styles/  main.ts  config.ts  global.css
dev/                  本地开发 API（读写本地内容仓库，非生产）
platforms/            其它部署平台适配（Cloudflare Worker / EdgeOne 云函数 / Vercel）
scripts/              API 与界面回归测试（node:test + Playwright）
```

## 本地开发

```bash
pnpm install
pnpm dev            # 界面：http://127.0.0.1:5173/admin/（/api 代理到 8788）
pnpm dev:api        # API：内容根目录默认 ../first-blog，写入本地仓库文件
```

登录密码走 `WRITING_PASSWORD`（或 `WRITING_PASSWORD_HASH`），见 `.env.example`。

## 生产构建与部署（服务器 39.107.30.128）

```bash
pnpm build                                  # 构建管理界面 dist/
node node_modules/esbuild/bin/esbuild server.mjs --bundle --platform=node --format=esm \
  --target=node22 --outfile=server.bundle.mjs \
  --banner:js="import { createRequire as __createRequire } from 'node:module'; const require = __createRequire(import.meta.url);"
# 上传 server.mjs + server.bundle.mjs + api/ + dist/（及源码）到 /opt/blog-admin/
```

### 当前线上部署（2026-12，单仓库布局）

- 服务器：`39.107.30.128:27926`。代码在 `/opt/blog/{user,admin}`，数据在 `/var/lib/blog-data`。
- Systemd：`blog-admin.service`（`User=blog-admin`，`UMask=0022`，`HOME=/var/lib/blog-admin`），
  `EnvironmentFile=/etc/blog-admin.env`，运行 `/opt/blog/admin/server.mjs`，监听 `127.0.0.1:8788`。
- nginx（`/etc/nginx/conf.d/blog-admin.conf`）：
  - `mourn.top` / `www.mourn.top` / 默认站点 → `/opt/blog/current`（指向上一次成功发布）
  - `/uploads/` → `/var/lib/blog-data/public/uploads/`
  - `admin.mourn.top` 的 `/admin/` 与 `/api/` → `127.0.0.1:8788`
- 内容保存后自动重建：`SITE_BUILD_COMMAND` 在 `/opt/blog/user` 执行 `pnpm build`，
  产物写入 `/var/lib/blog-data/releases/<version>`，成功后原子切换 `/opt/blog/current`；
  失败保留上一版，`GET /api/build/status` 可查状态，`POST /api/build/rebuild` 需登录。
- 单次重建耗时约 90 秒（1.6 GB 内存机器），构建期间旧版本继续对外服务。
- 升级：同步 `/opt/blog/{user,admin}` 后 `systemctl restart blog-admin`；数据目录不需要改动。

必需环境变量（`/etc/blog-admin.env`）：

| 变量 | 说明 |
| --- | --- |
| `WRITING_PASSWORD_HASH` 或 `WRITING_PASSWORD` | 后台登录，未配置时拒绝登录 |
| `WRITING_GITHUB_REPO` | `Lzvior/first-blog`（保存提交的目标仓库） |
| `GITHUB_TOKEN` | 该仓库 Contents 读写权限的 PAT |
| `IMGBED_BASE_URL` / `IMGBED_API_TOKEN` | 友链头像 / 内容图片图床（image.mourn.top） |
| `WRITING_SESSION_SECRET`（可选） | 会话签名密钥，缺省由密码哈希派生 |
| `WRITING_REPO_PREFIX` | 仓库内前台所在子目录。**必须与远端实际布局一致**：新单仓库结构推送后填 `user`；远端仍是旧布局时留空，否则会读到 0 篇文章 |

## 测试

```bash
pnpm test:api     # API 契约与安全回归（node --test）
pnpm test:ui      # 界面纯逻辑回归（node --test，无浏览器）
# 浏览器回归（需先启动 dev:api 与界面，或指向已部署实例）：
BROWSER_BASE_URL=http://127.0.0.1:5173 npx playwright test scripts/test-admin-*-browser.mjs
```

## 与前台（first-blog）的边界

- 前台只保留展示层与 `/api/friend-status` 等公开接口调用；后台界面与写接口全部在本项目。
- 写请求带同源校验（`Origin` 必须等于 `Host`），部署时 nginx 需在 `/admin/`、`/api/` 上正确注入转发头。
