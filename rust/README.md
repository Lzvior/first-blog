# Rust workspace

first-blog 的 Rust 部分，与 `user/`（Astro + Svelte + Tailwind + Swup 前端）和 `admin/`（Svelte 管理台）配合使用。

| crate | 作用 |
| --- | --- |
| `blog-core` | 纯领域逻辑：LRC 双语解析、播放队列、EQ 预设、ACG 时区/倒计时、搜索分词与 BM25/相关推荐、五色板、AES-256-GCM 加密（兼容 `crypto-utils.ts` 格式）。 |
| `blog-wasm` | 浏览器 WASM 入口（`wasm-bindgen`），供 `public/wasm/` 产物使用：搜索查询、歌词、队列、EQ 预设、ACG 倒计时、色板、加解密。 |
| `blog-cli` | 构建期原生工具：`search-build`（扫描 Astro `dist` 生成搜索索引）、`palette`、`audio-probe`（真实解码探测，识别 WAV 封装 MP3 与伪装文件）、`typst`（调用官方 Typst CLI 输出 SVG）。 |
| `blogd` | Axum + Tokio 常驻后台服务，逐步替代 `admin/server.mjs` 的 Node 运行时；覆盖范围、切换与回滚见 `blogd/README.md`。 |

## 工具链

- Rust stable（已验证 1.101）与 MSVC 链接器；
- `rustup target add wasm32-unknown-unknown`；
- `cargo install wasm-bindgen-cli --version <与 Cargo.lock 中 wasm-bindgen 一致> --locked`；
- 官方 Typst CLI（已验证 0.15.1），可通过 `TYPST_BIN` 指定；
- 可选 `wasm-opt`（未安装时直接使用 wasm-bindgen 产物）。

## 常用命令

```powershell
cd rust
cargo test -p blog-core                 # 领域逻辑单元测试
cargo build -p blog-cli                 # 构建期原生工具
cargo build -p blog-wasm --target wasm32-unknown-unknown --release
wasm-bindgen --target web --out-dir ../user/public/wasm --out-name blog_wasm `
  target/wasm32-unknown-unknown/release/blog_wasm.wasm
cargo check -p blogd                    # 后台服务
```

或在前端目录执行 `pnpm wasm` 重新生成 WASM 产物。

## 前端接入

- 搜索：`user/public/wasm/search.js` 懒加载 `blog_wasm.js` 与 `/search-index/zh-CN.json`，导出与 Pagefind 兼容的 `options/search`，`SearchModal`、`AdvancedSearch`、Navbar 预载无需改动。索引由 `pnpm build` 末尾的 `node scripts/rust-tools.mjs search-build dist dist/search-index` 生成。
- 音乐：`user/src/utils/music-engine.ts` 使用 WASM 解析歌词、推进队列、读取 EQ 预设，并驱动浏览器 Web Audio 三段均衡与 16 段频谱；`window.__fireflyMusic` 与 `fm:*` 事件保持兼容。
- 加密块：`user/src/plugins/rehype-encrypt-block.mjs` 构建期加密，`EncryptedBlockManager.svelte` 调用 WASM `decrypt_content` 解密；RSS / llm-wiki 通过 `stripEncryptBlocks` 移除密文块。
- 构建期工具定位：`user/scripts/rust-tools.mjs` 依次查找 `BLOG_CLI_BIN`、`rust/target/release/blog-cli`、`rust/target/debug/blog-cli`，缺失时明确失败。

## 部署注意

- 原生二进制不提交仓库。发布机安装工具链后编译一次；保存内容触发的重建直接调用已安装的 `blog-cli` 与 `typst`。
- 前端构建机需能执行 `blog-cli search-build`；WASM 产物与 Typst 均在构建期或产物中，不需要访客安装任何东西。
