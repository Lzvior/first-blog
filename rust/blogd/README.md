# blogd（Rust 常驻后台服务）

`blogd` 是 `admin/` Node 后台（`server.mjs` + `api/_lib`）的 Rust 迁移实现：Axum + Tokio 常驻服务，
前端管理台仍是 `admin/dist` 的 Svelte 静态页面，通过 HTTP 调用本服务的 `/api/writing/*` 接口。
目标是替换线上 `blog-admin.service`（Node）的运行时，接口契约与 Node 版保持兼容。

## 模块结构

```
src/
  main.rs            启动入口：读配置 → 恢复站点设置 → 监听 127.0.0.1:8788
  config.rs          环境变量解析（等价 repo-config.mjs + server.mjs 的 env 部分）
  state.rs           进程共享状态（配置可热切换站点设置，不修改进程环境变量）
  session.rs         密码校验（scrypt / SHA-256 兼容）、HMAC Cookie 会话、同源校验、登录限流
  frontmatter.rs     安全 Frontmatter 解析（只允许 YAML/JSON，禁用 JS 引擎）与序列化
  paths.rs           路径/仓库/日期校验（与 writing-handler.mjs 的 VALID_SEGMENT 等一致）
  store.rs           ContentStore trait + LocalStore（服务器本地）+ GitHubStore 包装 + 镜像
  github.rs          GitHub Contents API 存储（版本冲突、raw 二进制回退）
  content.rs         内容模块执行（content-management.mjs）、文章元数据与 buildMarkdown
  validation.rs      friends/navigation/gallery/sidebar/announcements 等模块校验
  friend_data.rs     friendWebUrl / friendUrlKey / normalizeFriendDraft 的 Rust 移植
  friends.rs         友链申请队列（本地 JSON）、审核、webhook 通知
  friend_status.rs   公开友链状态（GitHub 报告白名单脱敏 + 5 分钟缓存）
  imgbed.rs          Cloudflare ImgBed 兼容图床上传（multipart，Bearer，禁止重定向）
  settings.rs        站点设置（server / repo-auto / repo 模式）保存与恢复
  build.rs           串行防抖构建 + releases 原子切换（content-build.mjs + site-publisher.mjs）
  error.rs           统一 `{ "error": "..." }` 错误响应
  api/               路由与处理器（auth/posts/content/images/settings/friends/build/public）
tests/routes.rs      路由集成测试（登录/会话/同源/文章/内容/图片/友链/构建状态）
```

## 运行

```powershell
# Windows（仓库根或任意目录）
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
cargo run -p blogd            # 默认 HOST=127.0.0.1 PORT=8788

# Linux 生产（编译后二进制 + systemd，见「部署切换」）
cargo build --release -p blogd
./target/release/blogd
```

进程默认在 `rust/blogd` 相对目录下查找 `admin/dist`（`UI_DIR` 可覆盖）作为静态 UI 根；
`/` 及非 `/api` 路径按 Node 版规则回退到 `index.html`（SPA），`/api/*` 未实现路径返回 JSON 404。

## 环境变量（与 `/etc/blog-admin.env` 现有键完全一致）

| 变量 | 说明 |
| --- | --- |
| `WRITING_PASSWORD` / `WRITING_PASSWORD_HASH` | 登录密码；`WRITING_PASSWORD` 优先（按 SHA-256 参与会话密钥派生），HASH 支持 `scrypt$N$r$p$salt$hash` 与旧版 64 位 SHA-256 hex |
| `WRITING_SESSION_SECRET` | 会话签名密钥；缺省沿用 Node 的 `firefly-writing-session:<密码哈希>` 派生方式 |
| `WRITING_STORAGE_MODE` | `server`（服务器本地存储）或 `repo`（直接读写远端仓库），缺省 `repo` |
| `WRITING_SERVER_ROOT` | server 模式内容根目录（即 `/var/lib/blog-data`） |
| `WRITING_REPO_MIRROR` | server 模式下可选 `github`/`cnb` 单向镜像；`0/none/off/false` 关闭 |
| `WRITING_REPO_PREFIX` | 仓库内前台子目录（如 `user`），repo 与镜像写入时拼接 |
| `WRITING_GITHUB_REPO` / `WRITING_GITHUB_BRANCH` / `GITHUB_TOKEN`（`GH_TOKEN` 兜底） | GitHub 存储配置 |
| `CNB_REPO` / `CNB_BRANCH` / `CNB_TOKEN` | CNB 配置（**适配器未实现，见下**） |
| `IMGBED_BASE_URL` / `IMGBED_API_TOKEN` | 友链头像图床（必须 HTTPS） |
| `SITE_RELEASES_DIR` / `SITE_CURRENT_LINK` / `SITE_BUILD_COMMAND` | 三者齐备才启用保存后自动重建 |
| `SITE_BUILD_CWD` / `SITE_BUILD_TIMEOUT_MS` / `SITE_BUILD_DEBOUNCE_MS` / `SITE_BUILD_KEEP` | 构建参数，缺省与 Node 一致（15 分钟 / 15 秒 / 3） |
| `WRITING_SITE_SETTINGS_FILE` | 站点设置 JSON 路径；缺省 `<数据根>/site-settings.json`（启动时恢复模式） |
| `HOST` / `PORT` / `UI_DIR` | 监听与 UI 目录，缺省 `127.0.0.1:8788`、`admin/dist` |
| `PUBLIC_ALLOWED_ORIGIN` / `TRUST_PROXY_HEADERS` / `TRUST_CF_HEADERS` / `VERCEL` / `CF_PAGES` | CORS 与客户端 IP 可信头策略 |
| `FRIEND_APPLY_WEBHOOK` / `WECHAT_WORK_WEBHOOK` | 友链申请通知 webhook |
| `CONTENT_ROOT` | 仅作 `WRITING_SERVER_ROOT` 缺省时的数据根回退（申请队列/设置文件），与 Node 一致 |

## 已实现端点

| 端点 | 说明 |
| --- | --- |
| `GET /healthz` | `{ok:true, ui:<bool>}` |
| `POST /api/writing/auth`（含 `/` 尾斜杠变体） | 密码登录；Cookie 会话（HttpOnly/SameSite=Strict/Path=/api/writing/，HTTPS 时带 Secure）；限流 10 次/15 分钟，超限 429 + Retry-After |
| `POST /api/writing/logout` | 清除 Cookie（Max-Age=0） |
| `GET /api/writing/session` | 会话与存储状态（mode/storage/mirror/provider/repo/branch/tokenReady） |
| `GET /api/writing/posts`、`?file=` | 文章列表（frontmatter 元数据）/ 详情（带 version） |
| `POST /api/writing/posts`、`PUT`、`DELETE` | 创建（slug+.md，拒绝重复）/ 更新（version 冲突 409）/ 删除（带 version） |
| `POST /api/writing/images`、`DELETE` | 文章图片上传（dataURL ≤3 MiB → `src/content/posts/image/<slug>.assets/`）/ 删除（仅 image/ 路径） |
| `GET /api/writing/images/{*path}` | 文章图片预览（无 `image/` 段，nosniff + CSP） |
| `GET/POST/PUT/DELETE /api/writing/content/{module}`（含 `/settings/{module}`） | dynamic/notebooks/places/routines/friends/navigation/gallery/sponsors/feeds/sidebar/announcements；列表模块仅 PUT 整体保存，`source` 为字符串；SHA-256 版本冲突 409 |
| `POST /api/writing/content/{module}/images` | 模块图片上传（friends 走图床；gallery 需先保存相册；其余写 `public/uploads/<module>/`） |
| `GET/POST /api/writing/site-settings` | 站点部署方式读取与保存（`mode`/`provider`/`repo`/`branch`/`token`） |
| `GET/POST/DELETE /api/writing/friend-applications` | 友链申请列表 / 审核（approve 自动写入 friends.json）/ 删除 |
| `POST /api/public/friend-apply` | 公开友链申请（CORS、蜜罐、24h 3 次 IP 限流、webhook 通知） |
| `GET /api/friend-status` | 公开友链状态（GitHub 报告白名单脱敏，5 分钟缓存，503 降级） |
| `GET /api/build/status` | 构建状态；未鉴权只返回 `{enabled,state}`（本机直连或会话 Cookie 才给全量，含 logs/lastError/version） |
| `POST /api/build/rebuild` | 手动重建（同源校验 + 会话） |
| 其余 `/api/*` | JSON 404；非 `/api` 路径静态托管 + SPA 回退 |

所有写请求（`/api/writing/*` 非 GET）先做同源校验（`Origin` 必须等于 `x-forwarded-proto://x-forwarded-host`，`Sec-Fetch-Site: cross-site` 拒绝），与 Node 版一致。

## 未实现 / 明确 TODO

| 项 | 现状 |
| --- | --- |
| `POST /api/writing/site-settings/sync` | 未实现（需要 GitHub writeBatch 多文件提交）；调用返回 501。**如果依赖「服务器 → GitHub 手动同步」按钮，切换前必须先实现** |
| CNB 存储适配器（`cnb-store.mjs` 等价物） | 未实现；repo 模式选 cnb 或 site-settings 切到 cnb 返回 501 并阻止保存 |
| `POST /api/writing/audio` | 预留路由，返回 501 TODO（音频格式校验/存储上限未定义，不伪造通过） |
| GitHub default-branch 缓存 | 每次请求现查（`WRITING_GITHUB_BRANCH` 已配置时零开销）；Node 有进程内 64 条缓存，行为差异仅影响未配置 branch 的 repo 模式 |
| 会话吊销/集中式限流 | 与 Node 相同，均为进程内实现，多实例部署需共享存储（未做） |

## 与 Node 契约的差异（已核对实现与测试）

- **会话/密码完全兼容**：Node 生成的 `scrypt$16384$8$1$...` 哈希与 HMAC-SHA256 Cookie 均在 Rust 单测中用 Node 产出的真实向量验证互通；`WRITING_SESSION_SECRET` 缺省派生公式一致。旧哈希可直接沿用，无需重置密码。
- **本地存储版本号**：server 模式版本为内容 SHA-256（与 `createLocalStore` 相同），远端为 blob/commit SHA。镜像失败只报告不回滚，与 `mirroredStore` 一致。
- **构建编排**：串行 + 防抖合并 + 构建中补跑一次 + 失败保留上一版本 + releases 按时间裁剪（跳过 current），与 `createContentBuild`/`createSitePublisher` 测试语义一致；`current` 在 Windows 用 junction（无需管理员）、Linux 用目录符号链接。
- **构建日志**：Node 版直接继承 stdio；Rust 版捕获到环形缓冲（最近 200 行，经 `GET /api/build/status` 的 `logs` 暴露，未鉴权请求不可见），同时转发到服务 stderr（journalctl 可查）。
- **site-settings**：保存/恢复语义与 Node 相同（server / repo-auto / repo，providers 配置覆盖 env），但**不修改进程环境变量**而是更新进程内配置；保存的 JSON 文件格式与 Node 版一致（可互相读取）。
- **`/api/writing/posts` 的 storage 字段**、错误文案、HTTP 状态码（400/401/403/404/409/413/429/500/501/502/503/504）均按 Node 实现保留。

## 切换部署（39.107.30.128）

1. 编译：在 Linux 服务器（或交叉编译）执行 `cargo build --release -p blogd`，上传 `blogd` 二进制到 `/opt/blog/admin/`。
2. 保持 `/etc/blog-admin.env` 不变（全部键兼容）；确认不需要 `site-settings/sync` 按钮（未实现）。
3. 新建 `/etc/systemd/system/blogd.service`（参考 `blog-admin.service`）：`ExecStart=/opt/blog/admin/blogd`，`EnvironmentFile=/etc/blog-admin.env`，`User=blog-admin`，`UMask=0022`，`HOME=/var/lib/blog-admin`。
4. `systemctl stop blog-admin && systemctl start blogd`；nginx 反代无需改动（仍是 `127.0.0.1:8788`）。
5. 验证：`curl http://127.0.0.1:8788/healthz`；后台登录后保存一篇文章，观察 `/api/build/status`（state: queued→building→idle，version 变化才算发布成功）。

## 回滚

1. `systemctl stop blogd && systemctl start blog-admin`（Node 版脚本未删除，数据目录未变更）。
2. 内容数据在 `/var/lib/blog-data`，两种运行时共享；无需数据迁移。
3. 若切换期间保存过内容且镜像失败，可手动用 Node 版同步按钮补推 GitHub。

## 本地开发与测试

```powershell
cargo test -p blogd          # 48 单元 + 11 路由集成测试
cargo fmt -p blogd           # rustfmt
cargo check -p blogd         # 类型检查
```

注意：测试需要可写临时目录；沙箱环境下如系统 `%TEMP%` 受限，可将 `TEMP`/`TMP` 指向工作区内目录（如 `rust/target/tmp-test`）。
