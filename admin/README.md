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

### 当前线上部署（2026-12）

- 服务器：`39.107.30.128:27926`，目录 `/opt/blog-admin/`（源码 + `dist/` + `server.bundle.mjs`）。
- Systemd：`blog-admin.service`，`EnvironmentFile=/etc/blog-admin.env`，运行
  `/opt/firefly-node/bin/node /opt/blog-admin/server.bundle.mjs`，监听 `127.0.0.1:8788`。
- nginx：`/etc/nginx/conf.d/blog-admin.conf`。`blog.mourn.top` 的 `/` 301 到 `https://mourn.top/`，
  `/admin/` 与 `/api/` 反代 8788；`mourn.top` 的 `/admin/` 与 `/api/` 同样反代 8788。
- 访问入口：`https://mourn.top/admin/`（需 EdgeOne/反代把 `/admin` 与 `/api` 转到本机 80）；
  备用 `http://blog.mourn.top/admin/`（HTTPS 由前置代理负责；登录 Cookie 带 Secure，生产请走 HTTPS）。
- 升级：替换 `/opt/blog-admin` 内容后 `systemctl restart blog-admin`。

必需环境变量（`/etc/blog-admin.env`）：

| 变量 | 说明 |
| --- | --- |
| `WRITING_PASSWORD_HASH` 或 `WRITING_PASSWORD` | 后台登录，未配置时拒绝登录 |
| `WRITING_GITHUB_REPO` | `Lzvior/first-blog`（保存提交的目标仓库） |
| `GITHUB_TOKEN` | 该仓库 Contents 读写权限的 PAT |
| `IMGBED_BASE_URL` / `IMGBED_API_TOKEN` | 友链头像 / 内容图片图床（image.mourn.top） |
| `WRITING_SESSION_SECRET`（可选） | 会话签名密钥，缺省由密码哈希派生 |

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
