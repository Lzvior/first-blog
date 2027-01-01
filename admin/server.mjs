/**
 * 独立后台 Node 运行时：
 *   - /                     → 静态托管构建产物（dist/，含 SPA 回退）
 *   - /api/writing/*        → 内容管理 API（同 Vercel/Cloudflare/EdgeOne 函数的 Web 契约）
 *   - /api/friend-status   → 友链状态公开接口（只读）
 *   - /healthz             → 部署探活
 *
 * 部署形态：systemd 服务监听 127.0.0.1:8788，nginx 将 admin.mourn.top 整站反代到该端口。
 * 协议/host 以 x-forwarded-proto / x-forwarded-host 为准（nginx 已配置），
 * 保证 requireSameOrigin 在 TLS 终结后的站点域上校验正确。
 */
import http from 'node:http';
import { createReadStream, existsSync } from 'node:fs';
import { stat } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { handleWritingRequest } from './api/_lib/writing-handler.mjs';
import {
  createFriendStatusService,
  FRIEND_STATUS_CACHE_CONTROL,
} from './api/_lib/friend-status.mjs';
import { MAX_REQUEST_BYTES } from './api/_lib/writing-session.mjs';
import { createContentBuild } from './api/_lib/content-build.mjs';
import { createSitePublisher } from './api/_lib/site-publisher.mjs';
import { loadSiteSettings } from './api/_lib/site-settings.mjs';
import { submitFriendApplication } from './api/_lib/friend-apply.mjs';
import { createLocalStore } from './api/_lib/content-management.mjs';
import { cookieSession, verifySession } from './api/_lib/writing-session.mjs';
import { spawn } from 'node:child_process';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const UI_DIR = path.resolve(process.env.UI_DIR || path.join(HERE, 'dist'));
const HOST = process.env.HOST || '127.0.0.1';
const PORT = Number(process.env.PORT || 8788);

// 服务器模式下的前台发布：保存内容后串行重建并原子切换，不整站重新部署
const SITE_RELEASES_DIR = String(process.env.SITE_RELEASES_DIR || '').trim();
const SITE_CURRENT_LINK = String(process.env.SITE_CURRENT_LINK || '').trim();
const SITE_BUILD_COMMAND = String(process.env.SITE_BUILD_COMMAND || '').trim();
const SITE_BUILD_CWD = String(process.env.SITE_BUILD_CWD || HERE).trim();
const BUILD_DEBOUNCE_MS = Number(process.env.SITE_BUILD_DEBOUNCE_MS || 15000);

/** 以流式子进程执行前台构建，避免把 stdout/stderr（原 16+16 MiB maxBuffer）缓存在 Node 堆内。 */
function runBuildCommand(command, { cwd, env, timeoutMs }) {
  return new Promise((resolve, reject) => {
    const shell = process.platform === 'win32' ? 'cmd' : 'sh';
    const args = process.platform === 'win32' ? ['/c', command] : ['-c', command];
    const child = spawn(shell, args, {
      cwd,
      env,
      stdio: ['ignore', 'inherit', 'inherit'],
    });
    let settled = false;
    let forceKillTimer;
    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      child.kill('SIGTERM');
      forceKillTimer = setTimeout(() => child.kill('SIGKILL'), 5000);
      forceKillTimer.unref?.();
      reject(new Error(`前台构建超时（>${timeoutMs}ms）`));
    }, timeoutMs);
    timer.unref?.();
    const cleanup = () => {
      clearTimeout(timer);
      if (forceKillTimer) clearTimeout(forceKillTimer);
    };
    child.on('error', (error) => {
      cleanup();
      if (!settled) {
        settled = true;
        reject(error);
      }
    });
    child.on('close', (code, signal) => {
      cleanup();
      if (settled) return;
      settled = true;
      if (code === 0) resolve();
      else reject(new Error(`前台构建失败（exit=${code ?? 'null'}, signal=${signal ?? 'none'}）`));
    });
  });
}

function isDirectLoopback(req) {
  const remote = String(req.socket?.remoteAddress || '').trim();
  const isLoopback = remote === '127.0.0.1' || remote === '::1' || remote === '::ffff:127.0.0.1';
  if (!isLoopback) return false;
  // 经 nginx 反代过来的请求会带转发头，不能当作本机直连运维调用。
  return !req.headers['x-forwarded-for'] && !req.headers['x-real-ip'] && !req.headers['x-forwarded-host'];
}

const siteBuild = SITE_RELEASES_DIR && SITE_CURRENT_LINK && SITE_BUILD_COMMAND
  ? createContentBuild({
      debounceMs: BUILD_DEBOUNCE_MS,
      publisher: createSitePublisher({
        releasesDir: SITE_RELEASES_DIR,
        currentLink: SITE_CURRENT_LINK,
        keep: Number(process.env.SITE_BUILD_KEEP || 3),
        build: async (outputDir, { reason }) => {
          const started = Date.now();
          await runBuildCommand(SITE_BUILD_COMMAND, {
            cwd: SITE_BUILD_CWD,
            env: {
              ...process.env,
              SITE_OUTPUT_DIR: outputDir,
              SITE_BUILD_REASON: reason,
            },
            timeoutMs: Number(process.env.SITE_BUILD_TIMEOUT_MS || 15 * 60 * 1000),
          });
          const version = `build-${new Date().toISOString().replace(/[:.]/g, '-')}-${Date.now() - started}`;
          return { version };
        },
      }),
    })
  : null;

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.webp': 'image/webp',
  '.avif': 'image/avif',
  '.gif': 'image/gif',
  '.json': 'application/json; charset=utf-8',
  '.txt': 'text/plain; charset=utf-8',
  '.ico': 'image/x-icon',
  '.woff': 'font/woff',
  '.woff2': 'font/woff2',
  '.map': 'application/json',
};

function readBody(req) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let size = 0;
    req.on('data', (chunk) => {
      size += chunk.length;
      if (size > MAX_REQUEST_BYTES + 64 * 1024) {
        reject(Object.assign(new Error('请求体过大，图片上限为 3 MiB'), { status: 413 }));
        req.destroy();
        return;
      }
      chunks.push(chunk);
    });
    // 直接返回 Buffer，避免 UTF-8 字符串往返多占 2 份请求体内存。
    req.on('end', () => resolve(Buffer.concat(chunks)));
    req.on('error', reject);
  });
}

/** node 请求 → Web Request；协议/host 信任 nginx 注入的 x-forwarded-* 头。 */
function toWebRequest(req, body) {
  const forwardedHost = String(req.headers['x-forwarded-host'] || req.headers.host || 'localhost')
    .split(',')[0]
    .trim();
  const forwardedProto = String(req.headers['x-forwarded-proto'] || '')
    .split(',')[0]
    .trim();
  const protocol = forwardedProto || (req.socket?.encrypted ? 'https' : 'http');
  const url = new URL(req.url, `${protocol}://${forwardedHost}`);
  const headers = new Headers();
  for (const [name, value] of Object.entries(req.headers)) {
    if (value === undefined) continue;
    headers.set(name, Array.isArray(value) ? value.join(', ') : String(value));
  }
  const init = { method: req.method, headers };
  if (body != null) init.body = body;
  return new Request(url.href, init);
}

async function sendWebResponse(res, response) {
  res.statusCode = response.status;
  response.headers.forEach((value, key) => res.setHeader(key, value));
  // 必须按二进制缓冲写回，否则 /api/writing/images/* 等图片会被 UTF-8 解码破坏。
  const bytes = Buffer.from(await response.arrayBuffer());
  res.end(bytes);
}

const friendService = createFriendStatusService({ env: process.env });

async function serveStatic(res, pathname) {
  // 独立域名根路径部署：所有非 /api 路径都映射到 UI 根目录
  const relative = pathname.replace(/^\/+/, '');
  let target = relative === '' || relative === 'index.html'
    ? path.join(UI_DIR, 'index.html')
    : path.normalize(path.join(UI_DIR, relative));
  if (!target.startsWith(UI_DIR + path.sep)) {
    res.statusCode = 404;
    res.end('Not found');
    return;
  }
  let fileSize = null;
  try {
    const info = await stat(target);
    if (!info.isFile()) {
      target = path.join(UI_DIR, 'index.html');
      fileSize = (await stat(target)).size;
    } else {
      fileSize = info.size;
    }
  } catch {
    target = path.join(UI_DIR, 'index.html'); // SPA 回退：/#writing 等路由
    fileSize = (await stat(target)).size;
  }
  const ext = path.extname(target).toLowerCase();
  const hashedAsset = /\/(assets|_astro)\//.test(target.slice(UI_DIR.length + 1)) || ext === '.js' || ext === '.css';
  res.statusCode = 200;
  res.setHeader('Content-Type', MIME[ext] || 'application/octet-stream');
  if (fileSize !== null) res.setHeader('Content-Length', String(fileSize));
  res.setHeader('Cache-Control', hashedAsset ? 'public, max-age=31536000, immutable' : 'no-store');
  const stream = createReadStream(target);
  stream.on('error', () => {
    if (!res.headersSent) {
      res.statusCode = 404;
      res.end('Not found');
    } else {
      res.destroy();
    }
  });
  stream.pipe(res);
}

const server = http.createServer(async (req, res) => {
  let url;
  try {
    url = new URL(req.url, `http://${req.headers.host || 'localhost'}`);
  } catch {
    res.statusCode = 400;
    res.end('Bad request');
    return;
  }
  let pathname;
  try {
    pathname = decodeURIComponent(url.pathname);
  } catch {
    pathname = url.pathname; // 非法百分号编码按原路径处理
  }
  try {
    if (url.pathname === '/healthz') {
      res.setHeader('Content-Type', 'application/json; charset=utf-8');
      res.end(JSON.stringify({ ok: true, ui: existsSync(path.join(UI_DIR, 'index.html')) }));
      return;
    }
    if (url.pathname === '/api/writing' || url.pathname.startsWith('/api/writing/')) {
      const body = ['GET', 'HEAD', 'OPTIONS'].includes(req.method)
        ? undefined
        : await readBody(req);
      const webRequest = toWebRequest(req, body);
      const response = await handleWritingRequest(webRequest, process.env, {
        clientAddress: req.socket?.remoteAddress,
      });
      // 只有内容/设置变更才触发前台重建；登录、登出不影响页面内容
      const contentChanged =
        response.ok &&
        !['GET', 'HEAD', 'OPTIONS'].includes(req.method) &&
        !/^\/api\/writing\/(auth|logout|site-settings)(\/|$)/.test(url.pathname);
      const serverStorage =
        String(process.env.WRITING_STORAGE_MODE || '').trim().toLowerCase() === 'server';
      if (siteBuild && contentChanged && serverStorage) {
        void siteBuild.request(`${req.method} ${url.pathname}`).catch(error => {
          console.error('[blog-admin] 前台重建失败:', error?.message || error);
        });
      }
      await sendWebResponse(res, response);
      return;
    }
    if (url.pathname === '/api/build/status') {
      const headers = new Headers();
      for (const [name, value] of Object.entries(req.headers)) {
        if (value !== undefined) headers.set(name, Array.isArray(value) ? value.join(', ') : String(value));
      }
      const authorized = isDirectLoopback(req) || verifySession(cookieSession(headers), process.env);
      const status = siteBuild ? siteBuild.status() : { state: 'disabled' };
      res.statusCode = 200;
      res.setHeader('Content-Type', 'application/json; charset=utf-8');
      res.setHeader('Cache-Control', 'no-store');
      // 未鉴权公网请求只返回最小状态，避免暴露 version / lastError 等内部信息。
      res.end(JSON.stringify(
        authorized
          ? { enabled: Boolean(siteBuild), ...status }
          : { enabled: Boolean(siteBuild), state: status.state },
      ));
      return;
    }
    if (url.pathname === '/api/build/rebuild' && req.method === 'POST') {
      if (!siteBuild) {
        res.statusCode = 503;
        res.setHeader('Content-Type', 'application/json; charset=utf-8');
        res.end(JSON.stringify({ error: '未配置前台重建（SITE_BUILD_COMMAND）' }));
        return;
      }
      const headers = new Headers();
      for (const [name, value] of Object.entries(req.headers)) {
        if (value !== undefined) headers.set(name, Array.isArray(value) ? value.join(', ') : String(value));
      }
      // 浏览器写请求必须同源校验；无 Origin 的本机 CLI 运维调用（RUNBOOK）仍允许凭会话 Cookie 触发。
      const forwardedHost = String(req.headers['x-forwarded-host'] || req.headers.host || 'localhost')
        .split(',')[0]
        .trim();
      const forwardedProto = String(req.headers['x-forwarded-proto'] || '')
        .split(',')[0]
        .trim() || (req.socket?.encrypted ? 'https' : 'http');
      const expectedOrigin = `${forwardedProto}://${forwardedHost}`;
      const originHeader = headers.get('origin');
      const fetchSite = headers.get('sec-fetch-site');
      if ((originHeader && originHeader !== expectedOrigin) || fetchSite === 'cross-site') {
        res.statusCode = 403;
        res.setHeader('Content-Type', 'application/json; charset=utf-8');
        res.end(JSON.stringify({ error: '写请求来源无效，请从本站后台重试' }));
        return;
      }
      if (!verifySession(cookieSession(headers), process.env)) {
        res.statusCode = 401;
        res.setHeader('Content-Type', 'application/json; charset=utf-8');
        res.end(JSON.stringify({ error: '登录已过期，请重新登录' }));
        return;
      }
      const result = await siteBuild.request('manual');
      res.statusCode = result.ok ? 200 : 500;
      res.setHeader('Content-Type', 'application/json; charset=utf-8');
      res.setHeader('Cache-Control', 'no-store');
      res.end(JSON.stringify({ ...result, status: siteBuild.status() }));
      return;
    }
    const corsOrigin = String(process.env.PUBLIC_ALLOWED_ORIGIN || '*').trim() || '*';
    if (url.pathname === '/api/public/friend-apply' || url.pathname === '/api/public/friend-apply/') {
      const cors = {
        'Access-Control-Allow-Origin': corsOrigin,
        'Access-Control-Allow-Methods': 'POST, OPTIONS',
        'Access-Control-Allow-Headers': 'Content-Type, Accept',
      };
      if (req.method === 'OPTIONS') {
        res.writeHead(204, cors);
        res.end();
        return;
      }
      if (req.method !== 'POST') {
        res.writeHead(405, { ...cors, 'Content-Type': 'application/json; charset=utf-8', Allow: 'POST, OPTIONS' });
        res.end(JSON.stringify({ error: '此接口仅支持 POST' }));
        return;
      }
      try {
        const raw = await readBody(req);
        const webRequest = toWebRequest(req, raw);
        const result = await submitFriendApplication(webRequest, process.env, {
          clientAddress: req.socket?.remoteAddress,
          readFriends: async () => {
            const root = String(process.env.WRITING_SERVER_ROOT || process.env.CONTENT_ROOT || '').trim();
            if (!root) return [];
            const current = await createLocalStore(root).read('src/data/friends.json');
            if (!current) return [];
            const parsed = JSON.parse(current.source);
            return Array.isArray(parsed) ? parsed : [];
          },
        });
        res.writeHead(201, { ...cors, 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store' });
        res.end(JSON.stringify(result));
      } catch (error) {
        const status = Number.isInteger(error?.status) ? error.status : 500;
        res.writeHead(status, { ...cors, 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store' });
        res.end(JSON.stringify({ error: error?.message || '提交失败，请稍后重试' }));
      }
      return;
    }
    if (url.pathname === '/api/friend-status' || url.pathname === '/api/friend-status/') {
      const cors = { 'Access-Control-Allow-Origin': corsOrigin, 'Access-Control-Allow-Methods': 'GET, OPTIONS' };
      if (req.method === 'OPTIONS') {
        res.writeHead(204, cors);
        res.end();
        return;
      }
      if (req.method !== 'GET') {
        res.writeHead(405, { ...cors, Allow: 'GET', 'Content-Type': 'application/json; charset=utf-8' });
        res.end(JSON.stringify({ error: '此接口仅支持 GET' }));
        return;
      }
      try {
        const report = await friendService.read();
        res.writeHead(200, { ...cors, 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': FRIEND_STATUS_CACHE_CONTROL });
        res.end(JSON.stringify(report));
      } catch {
        res.writeHead(503, { ...cors, 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store' });
        res.end(JSON.stringify({ error: '友链检测结果暂不可用，请稍后重试' }));
      }
      return;
    }
    if (pathname.startsWith('/api/')) {
      // 未实现的接口一律 404，不能回落到 SPA 页面
      res.statusCode = 404;
      res.setHeader('Content-Type', 'application/json; charset=utf-8');
      res.setHeader('Cache-Control', 'no-store');
      res.end(JSON.stringify({ error: 'Not found' }));
      return;
    }
    await serveStatic(res, pathname);
  } catch (error) {
    const status = Number.isInteger(error.status) ? error.status : 500;
    if (!res.headersSent) {
      res.statusCode = status;
      res.setHeader('Content-Type', 'application/json; charset=utf-8');
      res.setHeader('Cache-Control', 'no-store');
    }
    res.end(JSON.stringify({ error: error.message || 'Internal error' }));
  }
});

await loadSiteSettings(process.env);

server.listen(PORT, HOST, () => {
  console.log(`[blog-admin] listening on http://${HOST}:${PORT} (UI: ${UI_DIR})`);
});
