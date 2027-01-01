import { randomUUID } from 'node:crypto';
import { articleDateError } from './article-validation.mjs';
import { createCnbStore } from './cnb-store.mjs';
import {
  createGithubStore,
  executeContent,
  uploadContentImage,
} from './content-management.mjs';
import { createLoginLimiter, loginClient } from './login-limiter.mjs';
import { buildSessionInfo, resolveStorageConfig } from './repo-config.mjs';
import matter from './safe-matter.mjs';
import { getSiteSettings, saveSiteSettings } from './site-settings.mjs';
import { syncServerContentToRemote } from './content-sync.mjs';
import {
  deleteFriendApplication,
  listFriendApplications,
  reviewFriendApplication,
} from './friend-apply.mjs';
import { friendUrlKey } from '../../src/utils/friend-data.mjs';
import { createWritingStore } from './storage.mjs';
import {
  assertRequestSize,
  cookieSession,
  MAX_IMAGE_BYTES,
  MAX_REQUEST_BYTES,
  requireSameOrigin,
  resolvePasswordHash,
  sessionCookie,
  signSession,
  verifyPassword,
  verifySession,
} from './writing-session.mjs';

const VALID_SEGMENT = /^[\p{L}\p{N}][\p{L}\p{N}._-]*$/u;
const IMAGE_MIME_TYPES = {
  'image/jpeg': '.jpg',
  'image/png': '.png',
  'image/webp': '.webp',
  'image/avif': '.avif',
  'image/gif': '.gif',
};
const IMAGE_DATA_URL_PATTERN =
  /^data:(image\/(?:jpeg|png|webp|avif|gif));base64,([A-Za-z0-9+/]+={0,2})$/;
const MAX_UPLOAD_SIZE = MAX_IMAGE_BYTES;
const GITHUB_API = 'https://api.github.com';
const GITHUB_TIMEOUT_MS = 30 * 1000;
const DEFAULT_POSTS_DIR = 'src/content/posts';
const LIST_SKIP_DIRS = new Set(['assets', 'image', 'node_modules']);
const READ_CONCURRENCY = 4;

class HttpError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

function json(data, status = 200, headers = {}) {
  return new Response(JSON.stringify(data), {
    status,
    headers: {
      'Content-Type': 'application/json; charset=utf-8',
      'Cache-Control': 'private, no-store',
      ...headers,
    },
  });
}

function fail(message, status = 400) {
  return json({ error: message }, status);
}

function formatDate(value) {
  if (!value) return '';
  if (value instanceof Date) {
    try {
      return value.toISOString().slice(0, 10);
    } catch {
      return '';
    }
  }
  return String(value).slice(0, 10);
}

function imageTimestamp() {
  const now = new Date();
  const pad = (value) => String(value).padStart(2, '0');
  return [
    now.getFullYear(),
    pad(now.getMonth() + 1),
    pad(now.getDate()),
    pad(now.getHours()),
    pad(now.getMinutes()),
    pad(now.getSeconds()),
  ].join('');
}

function resolveImageUpload(body) {
  const slug = String(body?.slug || '').trim();
  if (!slug || !VALID_SEGMENT.test(slug)) return null;
  const match = IMAGE_DATA_URL_PATTERN.exec(String(body?.dataUrl || ''));
  if (!match) return null;
  const image = Buffer.from(match[2], 'base64');
  if (image.length === 0 || image.length > MAX_UPLOAD_SIZE) return null;
  return {
    slug,
    image,
    extension: IMAGE_MIME_TYPES[match[1]],
  };
}

function buildMarkdown(fm, content, existing = {}) {
  const data = {
    ...existing,
    title: String(fm.title || '').trim(),
    published: formatDate(fm.published) || formatDate(new Date()),
    description: String(fm.description || ''),
    image: String(fm.image || ''),
    tags: Array.isArray(fm.tags)
      ? fm.tags.map((t) => String(t)).filter(Boolean)
      : [],
    category: String(fm.category || ''),
    draft: fm.draft === true,
    lang: String(fm.lang ?? existing.lang ?? ''),
  };
  const updated = formatDate(fm.updated);
  if (updated) data.updated = updated;
  else delete data.updated;
  let md = matter.stringify(String(content || ''), data);
  md = md.replace(/^(published|updated): '(\d{4}-\d{2}-\d{2})'$/gm, '$1: $2');
  return md;
}

async function githubFetch(pathWithQuery, token, init = {}) {
  return fetch(`${GITHUB_API}${pathWithQuery}`, {
    ...init,
    headers: {
      Accept: 'application/vnd.github+json',
      Authorization: `Bearer ${token}`,
      'X-GitHub-Api-Version': '2022-11-28',
      'User-Agent': 'firefly-writing-api',
      ...init.headers,
    },
    signal: AbortSignal.timeout(GITHUB_TIMEOUT_MS),
  });
}

async function ghData(res, extra404 = 'GitHub 资源不存在') {
  if (res.ok) return res.json();
  if (res.status === 409 || res.status === 422)
    throw new HttpError(409, '版本冲突，请重新读取后合并');
  if (res.status === 404) throw new HttpError(404, extra404);
  if (res.status === 401 || res.status === 403) {
    throw new HttpError(
      500,
      'GitHub Token 认证失败或无权限（需要目标仓库 Contents 读写权限）',
    );
  }
  let message = `GitHub API 错误（HTTP ${res.status}）`;
  try {
    const data = await res.json();
    if (data.message) message = `GitHub：${data.message}`;
  } catch {
    // ignore non-JSON body
  }
  throw new HttpError(res.status === 422 ? 400 : 502, message);
}

const defaultBranchCache = new Map();
async function resolveGithubBranch(repo, token, configuredBranch) {
  if (configuredBranch) return configuredBranch;
  if (defaultBranchCache.has(repo)) return defaultBranchCache.get(repo);
  const data = await ghData(
    await githubFetch(`/repos/${repo}`, token),
    '仓库不存在或 Token 无权访问',
  );
  const branch = data.default_branch || 'main';
  if (defaultBranchCache.size >= 64) defaultBranchCache.clear();
  defaultBranchCache.set(repo, branch);
  return branch;
}

function isPostPath(path, postsDir = DEFAULT_POSTS_DIR) {
  if (!path.startsWith(`${postsDir}/`) || !/\.(md|mdx)$/i.test(path))
    return false;
  const rel = path.slice(postsDir.length + 1);
  const segments = rel.split('/');
  if (segments.some((s) => !VALID_SEGMENT.test(s) || s.includes('..')))
    return false;
  if (!segments[1] && LIST_SKIP_DIRS.has(segments[0])) return false;
  return true;
}

async function mapWithConcurrency(items, worker) {
  const results = [];
  for (let i = 0; i < items.length; i += READ_CONCURRENCY) {
    const chunk = items.slice(i, i + READ_CONCURRENCY);
    results.push(...(await Promise.all(chunk.map(worker))));
  }
  return results;
}

function parsePostMeta(file, version, md) {
  try {
    const { data: fm } = matter(md);
    return {
      file,
      version,
      title: String(fm.title || file),
      published: formatDate(fm.published),
      draft: fm.draft === true,
      category: String(fm.category || ''),
      tags: Array.isArray(fm.tags) ? fm.tags.map(String) : [],
      description: String(fm.description || ''),
    };
  } catch {
    return null;
  }
}

function parsePostDetail(file, version, md) {
  let frontmatter = {};
  let content = md;
  try {
    const parsed = matter(md);
    frontmatter = parsed.data;
    content = parsed.content;
  } catch {
    // fallback to raw content
  }
  return {
    file,
    version,
    frontmatter: {
      title: frontmatter.title || '',
      published: formatDate(frontmatter.published),
      updated: formatDate(frontmatter.updated),
      description: frontmatter.description || '',
      image: frontmatter.image || '',
      tags: Array.isArray(frontmatter.tags) ? frontmatter.tags : [],
      category: frontmatter.category || '',
      draft: frontmatter.draft === true,
      lang: frontmatter.lang || '',
    },
    content,
  };
}

async function readJson(request) {
  try {
    let body;
    if (typeof request.text === 'function') {
      const declaredSize = Number(request.headers.get('content-length') || 0);
      if (declaredSize > MAX_REQUEST_BYTES)
        throw new HttpError(413, '请求体过大，图片上限为 3 MiB');
      let text;
      if (request.body?.getReader) {
        const reader = request.body.getReader();
        const chunks = [];
        let size = 0;
        try {
          while (true) {
            const chunk = await reader.read();
            if (chunk.done) break;
            size += chunk.value.byteLength;
            if (size > MAX_REQUEST_BYTES) {
              await reader.cancel();
              throw new HttpError(413, '请求体过大，图片上限为 3 MiB');
            }
            chunks.push(Buffer.from(chunk.value));
          }
          text = Buffer.concat(chunks).toString('utf8');
        } finally {
          reader.releaseLock();
        }
      } else {
        text = await request.text();
      }
      assertRequestSize(text);
      body = JSON.parse(text);
    } else {
      body = await request.json();
    }
    return body && typeof body === 'object' ? body : null;
  } catch (error) {
    if (error?.status === 413) throw error;
    return null;
  }
}

function requireStorageReady(cfg) {
  if (!cfg.validRepo) {
    const hint =
      cfg.provider === 'cnb'
        ? '目标仓库未配置（需设置 CNB_REPO，格式为 org/repo）'
        : '目标仓库未配置（需设置 WRITING_GITHUB_REPO 或将站点部署在 Vercel）';
    throw new HttpError(400, hint);
  }
  if (!cfg.token) {
    const hint =
      cfg.provider === 'cnb'
        ? '未配置 CNB_TOKEN 环境变量（请在部署平台环境变量中添加后重新部署）'
        : '未配置 GITHUB_TOKEN 环境变量（Vercel 项目设置中添加后需重新部署）';
    throw new HttpError(500, hint);
  }
  return cfg;
}

const loginLimiter = createLoginLimiter();

function isServerStorage(env) {
  return String(env.WRITING_STORAGE_MODE || '').trim().toLowerCase() === 'server';
}

async function createRemoteStore(cfg) {
  if (cfg.provider === 'cnb') return createCnbStore(cfg);
  const branch = await resolveGithubBranch(cfg.repo, cfg.token, cfg.branch);
  return createGithubStore({
    repo: cfg.repo,
    branch,
    request: (path, init) => githubFetch(path, cfg.token, init),
  });
}

function repoPath(env, file) {
  if (isServerStorage(env)) return file;
  const prefix = String(env.WRITING_REPO_PREFIX || '')
    .trim()
    .replace(/^\/+|\/+$/g, '');
  return prefix ? `${prefix}/${file}` : file;
}

async function createRepositoryStore(env, cfg) {
  const remoteStore = await createRemoteStore(cfg);
  return (await createWritingStore(
    { ...env, WRITING_STORAGE_MODE: 'repo' },
    { remoteStore },
  )).store;
}

async function createServerStore(env) {
  const mirror = String(env.WRITING_REPO_MIRROR || '').trim().toLowerCase();
  let remoteStore = null;
  if (mirror && !['0', 'none', 'off', 'false'].includes(mirror)) {
    const cfg = resolveStorageConfig({
      ...env,
      WRITING_STORAGE_PROVIDER: mirror,
    });
    remoteStore = await createRemoteStore(requireStorageReady(cfg));
  }
  return (await createWritingStore(env, { remoteStore })).store;
}

export async function handleWritingRequest(
  request,
  env = process.env,
  { routeOverride, clientAddress } = {},
) {
  try {
    const url = new URL(request.url);
    if (!['GET', 'HEAD', 'OPTIONS'].includes(request.method)) {
      requireSameOrigin(request.headers, url.origin);
    }

    const suffix = routeOverride ?? url.searchParams.get('__suffix');
    const route =
      (suffix !== null && suffix !== undefined
        ? `/${String(suffix).replace(/^\/+/, '')}`
        : url.pathname.slice('/api/writing'.length)
      ).replace(/\/+$/, '') || '/';

    if (request.method === 'POST' && route === '/auth') {
      if (!resolvePasswordHash(env)) {
        return fail('请先配置 WRITING_PASSWORD 或 WRITING_PASSWORD_HASH', 503);
      }
      const retryAfter = loginLimiter.consume(
        loginClient(request, env, { clientAddress }),
      );
      if (retryAfter) {
        return json({ error: '登录尝试过多，请稍后重试' }, 429, {
          'Retry-After': String(retryAfter),
        });
      }
      const body = await readJson(request);
      if (!body || !verifyPassword(body.password, env)) {
        return fail('密码不正确', 401);
      }
      return json(buildSessionInfo(env), 200, {
        'Set-Cookie': sessionCookie(signSession(env), url.protocol === 'https:'),
      });
    }

    if (request.method === 'POST' && route === '/logout') {
      return json({ ok: true, authenticated: false }, 200, {
        'Set-Cookie': sessionCookie('', url.protocol === 'https:'),
      });
    }

    if (!verifySession(cookieSession(request.headers), env)) {
      return fail('登录已过期，请重新登录', 401);
    }

    if (request.method === 'GET' && route === '/session') {
      return json(buildSessionInfo(env));
    }

    if (request.method === 'GET' && route.startsWith('/images/')) {
      const rawSegments = route.slice('/images/'.length).split('/').filter(Boolean);
      let segments;
      try {
        segments = rawSegments.map((s) => decodeURIComponent(s));
      } catch {
        return fail('Invalid image path', 400);
      }
      if (
        segments.length < 2 ||
        segments.some(
          (s) =>
            s === '.' ||
            s === '..' ||
            s.includes('\\') ||
            s.includes('/') ||
            s.includes('\0'),
        )
      ) {
        return fail('Invalid image path', 400);
      }
      const rel = segments.join('/');
      const dotIndex = rel.lastIndexOf('.');
      const ext = dotIndex >= 0 ? rel.slice(dotIndex).toLowerCase() : '';
      const mimeByExt = {
        '.jpg': 'image/jpeg',
        '.jpeg': 'image/jpeg',
        '.png': 'image/png',
        '.webp': 'image/webp',
        '.avif': 'image/avif',
        '.gif': 'image/gif',
      };
      const contentType = mimeByExt[ext];
      if (!contentType) return fail('Unsupported image type', 400);
      const imagePath = `src/content/posts/image/${rel}`;
      let store;
      if (isServerStorage(env)) {
        store = await createServerStore(env);
      } else {
        // 仓库模式（GitHub/CNB）同样需要预览图片：由服务端凭 Token 读取后返回字节流。
        const ready = requireStorageReady(cfg);
        store = await createRepositoryStore(env, ready);
      }
      const raw = await store.readBinary(imagePath);
      if (!raw) return fail('Image not found', 404);
      return new Response(raw, {
        status: 200,
        headers: {
          'Content-Type': contentType,
          'Cache-Control': 'private, max-age=300',
          'X-Content-Type-Options': 'nosniff',
          'Content-Security-Policy': "default-src 'none'",
        },
      });
    }

    if (route === '/site-settings/sync') {
      if (request.method !== 'POST') return fail('Method not allowed', 405);
      const body = (await readJson(request)) || {};
      const provider = body.provider === 'cnb' ? 'cnb' : 'github';
      const overrideEnv = { ...env, WRITING_STORAGE_PROVIDER: provider };
      if (String(body.repo || '').trim()) {
        if (provider === 'cnb') overrideEnv.CNB_REPO = String(body.repo).trim();
        else overrideEnv.WRITING_GITHUB_REPO = String(body.repo).trim();
      }
      if (String(body.branch || '').trim()) {
        if (provider === 'cnb') overrideEnv.CNB_BRANCH = String(body.branch).trim();
        else overrideEnv.WRITING_GITHUB_BRANCH = String(body.branch).trim();
      }
      if (String(body.token || '').trim()) {
        if (provider === 'cnb') overrideEnv.CNB_TOKEN = String(body.token).trim();
        else overrideEnv.GITHUB_TOKEN = String(body.token).trim();
      }
      const ready = requireStorageReady(resolveStorageConfig(overrideEnv));
      const remoteStore = await createRemoteStore(ready);
      const result = await syncServerContentToRemote(env, { provider, remoteStore });
      return json({ ...result, repo: ready.repo, branch: ready.branch });
    }

    if (route === '/site-settings') {
      if (request.method === 'GET') return json(getSiteSettings(env));
      if (request.method === 'POST' || request.method === 'PUT') {
        return json(await saveSiteSettings(env, await readJson(request)));
      }
      return fail('Method not allowed', 405);
    }

    if (route === '/friend-applications') {
      if (request.method === 'GET') return json(await listFriendApplications(env));
      if (request.method === 'POST') {
        const body = await readJson(request);
        const result = await reviewFriendApplication(env, body, {
          writeFriends: async (friend) => {
            const store = isServerStorage(env)
              ? await createServerStore(env)
              : await createRepositoryStore(env, requireStorageReady(resolveStorageConfig(env)));
            const target = 'src/data/friends.json';
            const current = await store.read(target);
            let rows = [];
            if (current) {
              try { const parsed = JSON.parse(current.source); if (Array.isArray(parsed)) rows = parsed; } catch { /* 交由写入覆盖异常结构 */ }
            }
            const key = friendUrlKey(friend.siteurl);
            if (rows.some(item => friendUrlKey(String(item?.siteurl || '')) === key)) return false;
            rows.push(friend);
            await store.write(target, Buffer.from(`${JSON.stringify(rows, null, 2)}\n`), current?.version || null);
            return true;
          },
        });
        return json(result);
      }
      if (request.method === 'DELETE') {
        return json(await deleteFriendApplication(env, url.searchParams.get('id') || ''));
      }
      return fail('Method not allowed', 405);
    }

    const cfg = resolveStorageConfig(env);
    const POSTS_DIR = repoPath(env, DEFAULT_POSTS_DIR);

    if (route.startsWith('/content/') || route.startsWith('/settings/')) {
      const match = /^\/(?:content|settings)\/([a-z]+)(\/images)?$/.exec(route);
      if (!match) return fail('Not found', 404);
      const body =
        request.method === 'GET'
          ? Object.fromEntries(url.searchParams)
          : await readJson(request);
      if (match[2] && request.method !== 'POST') {
        return fail('Method not allowed', 405);
      }
      if (match[2] && match[1] === 'friends') {
        return json(await uploadContentImage(null, 'friends', body, env));
      }
      if (isServerStorage(env)) {
        const store = await createServerStore(env);
        return json(
          await (match[2]
            ? uploadContentImage(store, match[1], body, env)
            : executeContent(store, match[1], request.method, body || {})),
        );
      }
      const ready = requireStorageReady(cfg);
      const store = await createRepositoryStore(env, ready);
      return json(
        await (match[2]
          ? uploadContentImage(store, match[1], body, env)
          : executeContent(store, match[1], request.method, body || {})),
      );
    }

    if (request.method === 'GET' && route === '/posts') {
      const fileParam = url.searchParams.get('file');
      if (isServerStorage(env)) {
        const store = await createServerStore(env);
        if (fileParam) {
          if (!isPostPath(`${POSTS_DIR}/${fileParam.replace(/\\/g, '/')}`, POSTS_DIR)) {
            return fail('Invalid file name');
          }
          const current = await store.read(`${POSTS_DIR}/${fileParam}`);
          if (!current) return fail('Post not found', 404);
          return json(parsePostDetail(fileParam, current.version, current.source));
        }
        const files = (await store.list(POSTS_DIR)).filter(file => isPostPath(file, POSTS_DIR));
        const metas = await mapWithConcurrency(files, async fullPath => {
          const current = await store.read(fullPath);
          if (!current) return null;
          return parsePostMeta(fullPath.slice(POSTS_DIR.length + 1), current.version, current.source);
        });
        const mirrorRaw = String(env.WRITING_REPO_MIRROR || '').trim().toLowerCase();
        const mirror = mirrorRaw && !['0', 'none', 'off', 'false'].includes(mirrorRaw) ? mirrorRaw : null;
        return json({
          posts: metas.filter(Boolean).sort((a, b) => String(b.published).localeCompare(String(a.published))),
          mode: 'deployed',
          storage: 'server',
          mirror,
          provider: mirror || cfg.provider,
          tokenReady: cfg.tokenReady,
          repo: cfg.repo,
          branch: cfg.branch,
        });
      }
      const ready = requireStorageReady(cfg);

      if (ready.provider === 'cnb') {
        const store = await createRepositoryStore(env, ready);
        if (fileParam) {
          if (!isPostPath(`${POSTS_DIR}/${fileParam.replace(/\\/g, '/')}`, POSTS_DIR)) {
            return fail('Invalid file name');
          }
          const current = await store.read(`${POSTS_DIR}/${fileParam}`);
          if (!current) return fail('Post not found', 404);
          return json(parsePostDetail(fileParam, current.version, current.source));
        }
        const files = (await store.list(POSTS_DIR)).filter(file => isPostPath(file, POSTS_DIR));
        const metas = await mapWithConcurrency(files, async (fullPath) => {
          const current = await store.read(fullPath);
          if (!current) return null;
          return parsePostMeta(
            fullPath.slice(POSTS_DIR.length + 1),
            current.version,
            current.source,
          );
        });
        const posts = metas
          .filter(Boolean)
          .sort((a, b) => String(b.published).localeCompare(String(a.published)));
        return json({
          posts,
          mode: 'deployed',
          storage: 'repo',
          mirror: null,
          provider: 'cnb',
          repo: ready.repo,
          branch: ready.branch,
          tokenReady: ready.tokenReady,
        });
      }

      const branch = await resolveGithubBranch(
        ready.repo,
        ready.token,
        ready.branch,
      );
      if (fileParam) {
        if (!isPostPath(`${POSTS_DIR}/${fileParam.replace(/\\/g, '/')}`, POSTS_DIR)) {
          return fail('Invalid file name');
        }
        const data = await ghData(
          await githubFetch(
            `/repos/${ready.repo}/contents/${POSTS_DIR}/${fileParam
              .split('/')
              .map(encodeURIComponent)
              .join('/')}?ref=${encodeURIComponent(branch)}`,
            ready.token,
          ),
          'Post not found',
        );
        const md = Buffer.from(data.content || '', 'base64').toString('utf8');
        return json(parsePostDetail(fileParam, data.sha, md));
      }

      const treeData = await ghData(
        await githubFetch(
          `/repos/${ready.repo}/git/trees/${encodeURIComponent(branch)}?recursive=1`,
          ready.token,
        ),
        '仓库或分支不存在，或 Token 无权访问',
      );
      const files = (treeData.tree || [])
        .filter((e) => e.type === 'blob' && isPostPath(e.path, POSTS_DIR))
        .map((e) => ({ path: e.path, sha: e.sha }));
      const metas = await mapWithConcurrency(files, async (f) => {
        const file = f.path.slice(POSTS_DIR.length + 1);
        const data = await ghData(
          await githubFetch(
            `/repos/${ready.repo}/contents/${POSTS_DIR}/${file
              .split('/')
              .map(encodeURIComponent)
              .join('/')}?ref=${encodeURIComponent(branch)}`,
            ready.token,
          ),
          '文章不存在',
        );
        const md = Buffer.from(data.content || '', 'base64').toString('utf8');
        return parsePostMeta(file, data.sha, md);
      });
      const posts = metas
        .filter(Boolean)
        .sort((a, b) => String(b.published).localeCompare(String(a.published)));
      return json({
        posts,
        mode: 'deployed',
        storage: 'repo',
        mirror: null,
        provider: 'github',
        repo: ready.repo,
        branch,
        tokenReady: ready.tokenReady,
      });
    }

    if (request.method === 'POST' && route === '/images') {
      const body = await readJson(request);
      const upload = resolveImageUpload(body);
      if (!upload) return fail('Invalid image or file size');
      const fileName = `${upload.slug}-${imageTimestamp()}-${randomUUID()}${upload.extension}`;
      const remotePath = `src/content/posts/image/${upload.slug}.assets/${fileName}`;

      if (isServerStorage(env)) {
        const store = await createServerStore(env);
        await store.write(remotePath, upload.image, null);
        return json({ image: `./image/${upload.slug}.assets/${fileName}` });
      }

      const ready = requireStorageReady(cfg);

      if (ready.provider === 'cnb') {
        const store = await createRepositoryStore(env, ready);
        await store.write(
          remotePath,
          upload.image,
          null,
          `上传文章图片：${upload.slug}`,
        );
        return json({ image: `./image/${upload.slug}.assets/${fileName}` });
      }

      const branch = await resolveGithubBranch(
        ready.repo,
        ready.token,
        ready.branch,
      );
      // 与预览读取保持一致：仓库设置了子目录前缀时，图片也要写进该前缀下。
      const gitRemotePath = repoPath(env, remotePath);
      const put = await githubFetch(
        `/repos/${ready.repo}/contents/${gitRemotePath
          .split('/')
          .map(encodeURIComponent)
          .join('/')}`,
        ready.token,
        {
          method: 'PUT',
          body: JSON.stringify({
            message: `上传文章图片：${upload.slug}`,
            content: upload.image.toString('base64'),
            branch,
          }),
        },
      );
      await ghData(put, '图片上传失败');
      return json({ image: `./image/${upload.slug}.assets/${fileName}` });
    }

    if (request.method === 'DELETE' && route === '/images') {
      const body = (await readJson(request)) || {};
      // 兼容前端传入 /api/writing/images/... 与 (./)image/... 两种形式，统一归一化为 image/...
      const rawImage = String(body.image || '').trim();
      const normalized = rawImage.startsWith('/api/writing/images/')
        ? `image/${rawImage.slice('/api/writing/images/'.length).replace(/^\/+/, '')}`
        : rawImage.replace(/^\.\//, '').replace(/^\/+/, '');
      let segments;
      try {
        segments = normalized
          .split('/')
          .filter(Boolean)
          .map((s) => decodeURIComponent(s));
      } catch {
        return fail('Invalid image path', 400);
      }
      if (
        segments.length < 3 ||
        segments[0] !== 'image' ||
        segments.some(
          (s) =>
            s === '.' ||
            s === '..' ||
            s.includes('\\') ||
            s.includes('/') ||
            s.includes('\0'),
        )
      ) {
        return fail('只能删除文章引用的图片路径', 400);
      }
      const image = segments.join('/');
      if (!/\.(jpe?g|png|webp|avif|gif)$/i.test(image)) {
        return fail('Unsupported image type', 400);
      }
      const remotePath = `src/content/posts/${image}`;
      if (isServerStorage(env)) {
        const store = await createServerStore(env);
        const current = await store.read(remotePath);
        if (!current) return fail('图片不存在或已被删除', 404);
        await store.write(remotePath, null, current.version);
        return json({ ok: true, storage: 'server' });
      }
      const ready = requireStorageReady(cfg);
      if (ready.provider === 'cnb') {
        const store = await createRepositoryStore(env, ready);
        const current = await store.read(remotePath);
        if (!current) return fail('图片不存在或已被删除', 404);
        await store.write(remotePath, null, current.version, `删除文章图片：${image}`);
        return json({ ok: true, storage: 'repo', provider: 'cnb' });
      }
      const branch = await resolveGithubBranch(ready.repo, ready.token, ready.branch);
      const current = await githubFetch(
        `/repos/${ready.repo}/contents/${repoPath(env, remotePath)
          .split('/')
          .map(encodeURIComponent)
          .join('/')}?ref=${encodeURIComponent(branch)}`,
        ready.token,
      );
      if (current.status === 404) return fail('图片不存在或已被删除', 404);
      const data = await ghData(current, '图片不存在或已被删除');
      const del = await githubFetch(
        `/repos/${ready.repo}/contents/${repoPath(env, remotePath)
          .split('/')
          .map(encodeURIComponent)
          .join('/')}`,
        ready.token,
        {
          method: 'DELETE',
          body: JSON.stringify({
            message: `删除文章图片：${image}`,
            sha: data.sha,
            branch,
          }),
        },
      );
      await ghData(del, '删除失败');
      return json({ ok: true, storage: 'repo', provider: 'github' });
    }

    if (
      (request.method === 'POST' || request.method === 'PUT') &&
      route === '/posts'
    ) {
      const isCreate = request.method === 'POST';
      const body = await readJson(request);
      if (!body) return fail('Invalid JSON body');
      if (!String(body.title || '').trim()) return fail('Title is required');
      const dateError = articleDateError(body);
      if (dateError) return fail(dateError);

      let file;
      if (isCreate) {
        const slug = String(body.slug || '').trim();
        if (!slug || !VALID_SEGMENT.test(slug)) {
          return fail('Invalid slug (file name)');
        }
        file = `${slug}.md`;
      } else {
        file = String(body.file || '').trim().replace(/\\/g, '/');
        if (!file || !isPostPath(`${POSTS_DIR}/${file}`, POSTS_DIR)) {
          return fail('Invalid file name');
        }
        if (!body.version || typeof body.version !== 'string') {
          return fail('版本冲突，请重新读取后合并', 409);
        }
      }

      if (isServerStorage(env)) {
        // 自动同步模式下草稿也只留在服务器本地，发布（非草稿）才推送到平台
        const isDraftSave = body.draft === true;
        const store = isDraftSave
          ? (await createWritingStore({ ...env, WRITING_REPO_MIRROR: 'none' })).store
          : await createServerStore(env);
        const current = await store.read(`${POSTS_DIR}/${file}`);
        if (isCreate && current) return fail(`File ${file} already exists`, 409);
        if (!isCreate && !current) return fail('文章已删除，请重新读取后合并', 409);
        if (!isCreate && body.version !== current.version) {
          return fail('版本冲突，请重新读取后合并', 409);
        }
        const existingData = current ? matter(current.source).data : {};
        const md = buildMarkdown(body, body.content, existingData);
        const saved = await store.write(
          `${POSTS_DIR}/${file}`,
          Buffer.from(md, 'utf8'),
          current?.version || null,
        );
        return json({
          ok: true,
          storage: 'server',
          draft: isDraftSave,
          file,
          version: saved.version || '',
          commit: saved.commit,
          url: saved.commit?.url || '',
          ...(saved.mirror
            ? { mirror: saved.mirror }
            : isDraftSave ? { mirror: { ok: true, skipped: true, reason: 'draft' } } : {}),
        });
      }

      const ready = requireStorageReady(cfg);

      if (ready.provider === 'cnb') {
        const store = await createRepositoryStore(env, ready);
        const current = await store.read(`${POSTS_DIR}/${file}`);
        if (isCreate && current) return fail(`File ${file} already exists`, 409);
        if (!isCreate && !current) return fail('文章已删除，请重新读取后合并', 409);
        if (!isCreate && body.version !== current.version) {
          return fail('版本冲突，请重新读取后合并', 409);
        }
        const existingData = current ? matter(current.source).data : {};
        const md = buildMarkdown(body, body.content, existingData);
        const message = `${current ? '更新文章' : '发布文章'}：${String(body.title).trim() || file}`;
        const saved = await store.write(
          `${POSTS_DIR}/${file}`,
          Buffer.from(md, 'utf8'),
          current?.version || null,
          message,
        );
        return json({
          ok: true,
          storage: 'repo',
          draft: body.draft === true,
          file,
          version: saved.version || '',
          commit: saved.commit,
          url: saved.commit?.url || '',
        });
      }

      const branch = await resolveGithubBranch(
        ready.repo,
        ready.token,
        ready.branch,
      );
      const remotePath = `${POSTS_DIR}/${file
        .split('/')
        .map(encodeURIComponent)
        .join('/')}`;
      const existing = await githubFetch(
        `/repos/${ready.repo}/contents/${remotePath}?ref=${encodeURIComponent(branch)}`,
        ready.token,
      );
      if (existing.status === 401 || existing.status === 403) {
        return fail(
          'GitHub Token 认证失败或无权限（需要目标仓库 Contents 读写权限）',
          500,
        );
      }
      let sha = null;
      let existingData = {};
      if (existing.status === 200) {
        if (isCreate) return fail(`File ${file} already exists`, 409);
        const previous = await existing.json();
        if (body.version !== previous.sha) {
          return fail('版本冲突，请重新读取后合并', 409);
        }
        sha = previous.sha;
        existingData = matter(
          Buffer.from(previous.content || '', 'base64').toString('utf8'),
        ).data;
      } else if (existing.status === 404 && !isCreate) {
        return fail('文章已删除，请重新读取后合并', 409);
      } else if (existing.status !== 404) {
        return fail(`GitHub API 错误（HTTP ${existing.status}）`, 502);
      }

      const md = buildMarkdown(body, body.content, existingData);
      const put = await githubFetch(
        `/repos/${ready.repo}/contents/${remotePath}`,
        ready.token,
        {
          method: 'PUT',
          body: JSON.stringify({
            message: `${sha ? '更新文章' : '发布文章'}：${String(body.title).trim() || file}`,
            content: Buffer.from(md, 'utf8').toString('base64'),
            ...(sha ? { sha } : {}),
            branch,
          }),
        },
      );
      const data = await ghData(put, '提交失败');
      return json({
        ok: true,
        storage: 'repo',
        draft: body.draft === true,
        file,
        version: data.content?.sha || '',
        commit: {
          sha: data.commit?.sha || '',
          url: data.commit?.html_url || '',
        },
        url: data.commit?.html_url || '',
      });
    }

    if (request.method === 'DELETE' && route === '/posts') {
      const file = (url.searchParams.get('file') || '').trim().replace(/\\/g, '/');
      if (!file || !isPostPath(`${POSTS_DIR}/${file}`, POSTS_DIR)) {
        return fail('Invalid file name');
      }
      const version =
        url.searchParams.get('version') || (await readJson(request))?.version;
      if (!version || typeof version !== 'string') {
        return fail('版本冲突，请重新读取后合并', 409);
      }

      if (isServerStorage(env)) {
        const store = await createServerStore(env);
        const current = await store.read(`${POSTS_DIR}/${file}`);
        if (!current) return fail('文章已删除，请重新读取后合并', 409);
        if (version !== current.version) {
          return fail('版本冲突，请重新读取后合并', 409);
        }
        const saved = await store.write(`${POSTS_DIR}/${file}`, null, version);
        return json({
          ok: true,
          storage: 'server',
          commit: saved.commit,
          ...(saved.mirror ? { mirror: saved.mirror } : {}),
        });
      }

      const ready = requireStorageReady(cfg);

      if (ready.provider === 'cnb') {
        const store = await createRepositoryStore(env, ready);
        const current = await store.read(`${POSTS_DIR}/${file}`);
        if (!current) return fail('文章已删除，请重新读取后合并', 409);
        if (version !== current.version) {
          return fail('版本冲突，请重新读取后合并', 409);
        }
        let title = '';
        try {
          title = String(matter(current.source).data.title || '');
        } catch {
          // ignore
        }
        const saved = await store.write(
          `${POSTS_DIR}/${file}`,
          null,
          version,
          `删除文章：${title.trim() || file}`,
        );
        return json({ ok: true, commit: saved.commit });
      }

      const branch = await resolveGithubBranch(
        ready.repo,
        ready.token,
        ready.branch,
      );
      const remotePath = `${POSTS_DIR}/${file
        .split('/')
        .map(encodeURIComponent)
        .join('/')}`;
      const current = await githubFetch(
        `/repos/${ready.repo}/contents/${remotePath}?ref=${encodeURIComponent(branch)}`,
        ready.token,
      );
      if (current.status === 404) {
        return fail('文章已删除，请重新读取后合并', 409);
      }
      const data = await ghData(current, 'Post not found');
      if (version !== data.sha) {
        return fail('版本冲突，请重新读取后合并', 409);
      }
      let title = '';
      try {
        title = String(
          matter(Buffer.from(data.content || '', 'base64').toString('utf8'))
            .data.title || '',
        );
      } catch {
        // ignore
      }
      const del = await githubFetch(
        `/repos/${ready.repo}/contents/${remotePath}`,
        ready.token,
        {
          method: 'DELETE',
          body: JSON.stringify({
            message: `删除文章：${title.trim() || file}`,
            sha: data.sha,
            branch,
          }),
        },
      );
      const removed = await ghData(del, '删除失败');
      return json({
        ok: true,
        commit: {
          sha: removed.commit?.sha || '',
          url: removed.commit?.html_url || '',
        },
      });
    }

    return fail('Not found', 404);
  } catch (error) {
    return error?.name === 'TimeoutError' || error?.name === 'AbortError'
      ? fail('请求仓库超时，请稍后重试', 504)
      : fail(error?.message || 'Internal error', error?.status || 500);
  }
}
