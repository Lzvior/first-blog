/**
 * 本地开发用 API 服务（不用于生产部署）：
 *   node dev/dev-server.mjs
 *
 * 把 src 内容管理 API 挂到 127.0.0.1:8788，行为与线上 /api/writing 相同，
 * 但读写的是本地内容仓库（CONTENT_ROOT，默认 ../first-blog）而非 GitHub，
 * 配合 `vite --base /admin/` 的前端代理（/api → 127.0.0.1:8788）即可本地联调。
 *
 * 环境变量：
 *   CONTENT_ROOT        内容仓库根目录（含 src/content/posts 的 Git 仓库）
 *   PORT / HOST         默认 8788 / 127.0.0.1
 *   WRITING_PASSWORD    登录密码（与线上同一套会话契约）
 *   WRITING_DEV_PREVIEW=1 允许本机匿名只读预览
 */
import http from 'node:http';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { writingDevApi } from './writing-dev-api.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(process.env.CONTENT_ROOT || path.join(HERE, '..', 'first-blog'));
const HOST = process.env.HOST || '127.0.0.1';
const PORT = Number(process.env.PORT || 8788);
const preview = process.env.WRITING_DEV_PREVIEW === '1';

// writing-dev-api 的 middleware 契约（connect 风格）：prefix → handler(req, res, next)
const middlewares = new Map();
writingDevApi(root, { preview }).configureServer({
  middlewares: {
    use(prefix, handler) {
      middlewares.set(prefix, handler);
    },
  },
  watcher: { emit() {} }, // 独立服务里没有 Astro 热更新管线
});

const server = http.createServer((req, res) => {
  const prefix = [...middlewares.keys()].find((key) =>
    req.url.startsWith(key),
  );
  const handler = prefix ? middlewares.get(prefix) : null;
  if (!handler) {
    res.statusCode = 404;
    res.setHeader('Content-Type', 'application/json; charset=utf-8');
    res.end(JSON.stringify({ error: 'Not found' }));
    return;
  }
  handler(req, res, () => {});
});

server.listen(PORT, HOST, () => {
  console.log(`[blog-admin dev] http://${HOST}:${PORT} (content root: ${root}, preview: ${preview})`);
});
