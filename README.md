# 单仓库博客：前台 + 后台

同一仓库包含两个可独立部署的项目，部署平台上按需选择「根目录」。

```
user/     博客前台（Astro 7，静态构建；服务器上由后台触发重建）
admin/    管理后台（Svelte 5 + /api/writing 内容 API，Node 服务）
.github/  CI、友链巡检、友链自动更新
```

## 部署方式

| 目标平台 | 项目根目录 | 构建命令 | 输出目录 | 说明 |
| --- | --- | --- | --- | --- |
| EdgeOne Pages | `user` | `pnpm build && node scripts/assemble-edgeone-dist.mjs` | `user/dist` | 纯静态，内容来自仓库 |
| Cloudflare Pages | `user` | `pnpm build` | `user/dist` | 纯静态，内容来自仓库 |
| Vercel | `user` | `pnpm build` | `user/dist` | 纯静态，内容来自仓库 |
| 自有服务器（前台） | `user` | 由 `admin` 触发 | `releases/<version>` | 读取服务器数据目录 |
| 自有服务器（后台） | `admin` | `pnpm build` | `admin/dist` | `admin.mourn.top` |

> 平台接入时把「Root Directory / 项目根目录」分别设为 `user` 或 `admin` 即可，
> 不需要把整个仓库根当作项目根。
>
> 各平台配置已随 `user/` 提供：`user/edgeone.json`、`user/vercel.json`；
> Cloudflare Pages 只需构建命令 `pnpm build` 与输出目录 `dist`。

## 当前线上状态（2026-12）

- 前台：`/opt/blog/current` 静态托管，`mourn.top` 与服务器 IP 直连均可访问。
- 后台：`https://admin.mourn.top/` 根路径界面 + `/api/` 接口（不使用 `/admin` 子路径），`blog-admin.service` 监听 `127.0.0.1:8788`。
- 数据：`/var/lib/blog-data`，后台保存后约 90 秒完成重建并原子切换。
- 待外部条件：`mourn.top`、`admin.mourn.top` 的 DNS 解析与 HTTPS 证书。

## 数据放在哪里

不设置 `CONTENT_ROOT` 时前台读取仓库内 `user/src/content`、`user/src/data`
（EdgeOne / Cloudflare / Vercel 走这条）。

服务器部署设置 `CONTENT_ROOT=/var/lib/blog-data`，目录镜像仓库布局：

```
/var/lib/blog-data/
├─ src/content/{posts,spec,dynamic,life}
├─ src/data/*.json
├─ public/uploads/
└─ releases/            # 每次构建的产物，current 指向最新
```

后台 `WRITING_STORAGE_MODE=server` 时直接读写该目录；设置
`WRITING_REPO_MIRROR=github|cnb` 可额外单向同步到仓库，**同步失败不会回滚服务器数据**。

## 服务器部署

后台 `admin/`：

```bash
pnpm install && pnpm build          # 生成 admin/dist
node server.mjs                     # 监听 127.0.0.1:8788
```

关键环境变量（`/etc/blog-admin.env`）：

| 变量 | 说明 |
| --- | --- |
| `WRITING_PASSWORD_HASH` | 后台登录密码哈希 |
| `WRITING_STORAGE_MODE=server` | 内容存服务器 |
| `WRITING_SERVER_ROOT=/var/lib/blog-data` | 服务器数据根目录 |
| `WRITING_REPO_MIRROR=github` | 可选：同时同步仓库（`none` 关闭） |
| `WRITING_GITHUB_REPO` / `GITHUB_TOKEN` | 镜像目标与凭据 |
| `WRITING_REPO_PREFIX=user` | 仓库内前台所在的子目录 |
| `SITE_BUILD_COMMAND` | 保存后触发的重建命令 |
| `SITE_RELEASES_DIR` / `SITE_CURRENT_LINK` | 产物目录与 `current` 链接 |

保存内容后 `admin` 会防抖串行重建，成功才原子切换 `current`；失败保留上一版。

## 本地开发

```bash
cd user  && pnpm install && pnpm dev      # 前台
cd admin && pnpm install && pnpm dev:api  # 后台 API（读写 CONTENT_ROOT 或本地仓库）
```

## 测试

```bash
cd user  && pnpm check && node --test scripts/test-content-root.mjs
cd admin && pnpm test:api
```
