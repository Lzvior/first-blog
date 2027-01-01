import assert from 'node:assert/strict';
import test, { afterEach, mock } from 'node:test';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import http from 'node:http';
import { createLocalStore, executeContent } from '../api/_lib/content-management.mjs';
import handler from '../api/writing/[[...path]].js';
import { signSession, SESSION_COOKIE } from '../api/_lib/writing-session.mjs';
import { writingDevApi } from '../dev/writing-dev-api.mjs';

// 由 first-blog 的 scripts/test-project-hardening.mjs 拆分而来：
// 只保留后台（内容管理 API / 会话安全 / 登录限流 / 本地开发 API）部分；
// 前台（pagefind / 留言 / 分享 / 元数据）部分留在 first-blog 仓库。

const originalEnv = { ...process.env };
afterEach(() => { mock.restoreAll(); process.env = { ...originalEnv }; });
function configure() {
  Object.assign(process.env, { WRITING_PASSWORD: 'hardening-test-only', WRITING_GITHUB_REPO: 'test/repo', WRITING_GITHUB_BRANCH: 'main', GITHUB_TOKEN: 'test-only' });
  return `${SESSION_COOKIE}=${signSession()}`;
}
async function invoke(route, body) {
  return handler(new Request(`https://example.test/api/writing/${route}`, {
    method: 'POST', headers: { origin: 'https://example.test', cookie: configure() }, body: JSON.stringify(body),
  }));
}

test('content validation rejects executable Frontmatter engines before writing', async () => {
  const store = { read: async () => null, write: async () => { assert.fail('Rejected source must not be written'); } };
  for (const language of ['js', 'javascript', 'coffee', 'coffeescript']) {
    await assert.rejects(() => executeContent(store, 'notebooks', 'POST', { file: 'note.md', source: `---${language}\n({ title: "Safe test data" })\n---\nbody` }), /Frontmatter/);
  }
});

test('safe frontmatter accepts YAML aliases and JSON consistently', async () => {
  const { default: matter } = await import('../api/_lib/safe-matter.mjs');
  for (const lang of ['', 'yaml', 'yml', 'YAML']) {
    assert.equal(matter(`---${lang}\ntitle: Note\n---\nBody`).data.title, 'Note');
  }
  assert.equal(matter('---json\n{"title":"Note"}\n---\nBody').data.title, 'Note');
});

test('login attempt limits expire, isolate clients and retain abuse history after a successful password', async () => {
  const { createLoginLimiter } = await import('../api/_lib/login-limiter.mjs').catch(() => ({}));
  assert.equal(typeof createLoginLimiter, 'function');
  let now = 0;
  const limiter = createLoginLimiter({ limit: 3, windowMs: 15000, now: () => now, maxClients: 2 });
  for (let attempt = 0; attempt < 3; attempt++) assert.equal(limiter.consume('one'), 0);
  assert.equal(limiter.consume('one'), 15);
  assert.equal(limiter.consume('two'), 0);
  assert.equal(limiter.consume('three'), 15, 'capacity exhaustion fails closed without evicting active limits');
  now = 15001;
  assert.equal(limiter.consume('one'), 0);
});

test('online login rejects repeated attempts with Retry-After before evaluating a password', async () => {
  configure();
  process.env.VERCEL = '1';
  const login = password => handler(new Request('https://example.test/api/writing/auth', {
    method: 'POST', headers: { origin: 'https://example.test', 'x-vercel-forwarded-for': '192.0.2.100' }, body: JSON.stringify({ password }),
  }));
  for (let i = 0; i < 10; i++) assert.equal((await login('wrong')).status, 401);
  const response = await login('hardening-test-only');
  assert.equal(response.status, 429);
  assert.ok(Number(response.headers.get('Retry-After')) > 0);
});

test('content manager lists and edits MDX records with revision checks', async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'blog-hardening-'));
  try {
    const store = createLocalStore(root);
    const saved = await executeContent(store, 'notebooks', 'POST', { file: 'note.mdx', source: '---\ntitle: MDX\n---\n# A note' });
    assert.deepEqual((await executeContent(store, 'notebooks', 'GET')).items, [{ file: 'note.mdx' }]);
    assert.equal((await executeContent(store, 'notebooks', 'GET', { file: 'note.mdx' })).version, saved.version);
    await assert.rejects(() => executeContent(store, 'notebooks', 'PUT', { file: 'note.mdx', version: 'stale', source: '---\ntitle: Changed\n---' }), /冲突/);
  } finally { await fs.rm(root, { recursive: true, force: true }); }
});

test('online article saves reject impossible and invalid updated dates before GitHub', async () => {
  mock.method(globalThis, 'fetch', () => { assert.fail('Invalid dates must not reach GitHub'); });
  for (const dates of [{ published: '2026-02-30' }, { published: '2026-10-02', updated: 'invalid' }, { published: '2026-10-02', updated: '2026-02-30' }]) {
    assert.equal((await invoke('posts', { slug: 'note', title: 'Note', ...dates })).status, 400);
  }
});

test('online uploads in the same second create distinct image paths', async () => {
  const paths = [];
  mock.method(globalThis, 'fetch', async (url, init) => { assert.equal(init.method, 'PUT'); paths.push(String(url)); return Response.json({ content: { sha: 'image' } }); });
  const body = { slug: 'note', dataUrl: 'data:image/png;base64,aW1hZ2U=' };
  const first = await invoke('images', body);
  const second = await invoke('images', body);
  assert.equal(first.status, 200); assert.equal(second.status, 200);
  assert.notEqual(paths[0], paths[1]);
});

test('scrypt password hashing verifies safely and stays compatible with legacy SHA-256 hashes', async () => {
  const { createHash } = await import('node:crypto');
  const { hashPassword, verifyPassword, signSession, verifySession } = await import('../api/_lib/writing-session.mjs');
  const encoded = hashPassword('strong-test-password');
  assert.match(encoded, /^scrypt\$16384\$8\$1\$[A-Za-z0-9_-]+\$[A-Za-z0-9_-]+$/);
  const env = { WRITING_PASSWORD_HASH: encoded };
  assert.equal(verifyPassword('strong-test-password', env), true);
  assert.equal(verifyPassword('wrong-password', env), false);
  assert.equal(verifyPassword('strong-test-password', { WRITING_PASSWORD_HASH: `${encoded.slice(0, -1)}!` }), false);
  assert.equal(verifyPassword('strong-test-password', { WRITING_PASSWORD_HASH: 'scrypt$bad$8$1$AAAA$BBBB' }), false);
  const token = signSession(env);
  assert.equal(verifySession(token, env), true);
  const legacyHash = createHash('sha256').update('legacy-password').digest('hex');
  assert.equal(verifyPassword('legacy-password', { WRITING_PASSWORD_HASH: legacyHash }), true);
  assert.equal(verifyPassword('wrong', { WRITING_PASSWORD_HASH: legacyHash }), false);
});

test('loginClient trusts nginx proxy headers only when TRUST_PROXY_HEADERS is enabled', async () => {
  const { loginClient } = await import('../api/_lib/login-limiter.mjs');
  const reqWithRealIp = new Request('https://admin.example/api/writing/auth', {
    headers: { 'x-real-ip': '203.0.113.10', 'x-forwarded-for': '198.51.100.1, 203.0.113.11', 'cf-connecting-ip': '192.0.2.55' },
  });
  assert.equal(loginClient(reqWithRealIp, {}, { clientAddress: '127.0.0.1' }), '127.0.0.1');
  assert.equal(loginClient(reqWithRealIp, { TRUST_PROXY_HEADERS: '1' }, { clientAddress: '127.0.0.1' }), '203.0.113.10');
  assert.equal(loginClient(reqWithRealIp, { TRUST_CF_HEADERS: '1' }, { clientAddress: '127.0.0.1' }), '192.0.2.55');
  const reqBadRealIp = new Request('https://admin.example/api/writing/auth', {
    headers: { 'x-real-ip': 'not-an-ip', 'x-forwarded-for': '198.51.100.99, 203.0.113.25' },
  });
  assert.equal(loginClient(reqBadRealIp, { TRUST_PROXY_HEADERS: '1' }, { clientAddress: '127.0.0.1' }), '203.0.113.25');
  const reqInvalid = new Request('https://admin.example/api/writing/auth', {
    headers: { 'x-real-ip': 'not-an-ip', 'x-forwarded-for': 'also-bad' },
  });
  assert.equal(loginClient(reqInvalid, { TRUST_PROXY_HEADERS: '1' }, { clientAddress: '127.0.0.1' }), '127.0.0.1');
  assert.equal(loginClient(reqInvalid, { TRUST_PROXY_HEADERS: '1' }), 'unknown');
});

test('github readBinary falls back to raw download for files over 1 MiB', async () => {
  const { createGithubStore } = await import('../api/_lib/content-management.mjs');
  const expected = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x00, 0xff, 0xfe]);
  const calls = [];
  const store = createGithubStore({
    repo: 'owner/repo',
    branch: 'main',
    request: async (url, init) => {
      calls.push({ url, accept: init?.headers?.Accept || '' });
      if (init?.headers?.Accept === 'application/vnd.github.raw+json') {
        return new Response(expected, { status: 200 });
      }
      return Response.json({ type: 'file', size: 1500000, encoding: 'none', content: '' });
    },
  });
  const got = await store.readBinary('src/content/posts/image/big.assets/a.png');
  assert.deepEqual(got, expected);
  assert.equal(calls.length, 2);
  assert.equal(calls[1].accept, 'application/vnd.github.raw+json');
});

test('image GET and DELETE decode unicode slugs, block traversal, and harden headers', async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'blog-img-hardening-'));
  try {
    const imgDir = path.join(root, 'src/content/posts/image/cloudflare优选.assets');
    await fs.mkdir(imgDir, { recursive: true });
    const pngBytes = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0xff]);
    await fs.writeFile(path.join(imgDir, 'cover.png'), pngBytes);
    Object.assign(process.env, {
      WRITING_PASSWORD: 'hardening-test-only',
      WRITING_STORAGE_MODE: 'server',
      WRITING_SERVER_ROOT: root,
    });
    const cookie = `${SESSION_COOKIE}=${signSession()}`;

    const encodedSlug = encodeURIComponent('cloudflare优选.assets');
    const getRes = await handler(new Request(`https://example.test/api/writing/images/${encodedSlug}/cover.png`, {
      method: 'GET',
      headers: { cookie },
    }));
    assert.equal(getRes.status, 200);
    assert.equal(getRes.headers.get('x-content-type-options'), 'nosniff');
    assert.equal(getRes.headers.get('content-security-policy'), "default-src 'none'");
    assert.deepEqual(Buffer.from(await getRes.arrayBuffer()), pngBytes);

    const traversalRes = await handler(new Request('https://example.test/api/writing/images/foo.assets/%2e%2e%5csecret.png', {
      method: 'GET',
      headers: { cookie },
    }));
    assert.equal(traversalRes.status, 400);

    const encodedSlashRes = await handler(new Request('https://example.test/api/writing/images/foo.assets/..%2fsecret.png', {
      method: 'GET',
      headers: { cookie },
    }));
    assert.equal(encodedSlashRes.status, 400);

    const badExtRes = await handler(new Request('https://example.test/api/writing/images', {
      method: 'DELETE',
      headers: { origin: 'https://example.test', cookie },
      body: JSON.stringify({ image: '/api/writing/images/foo.assets/note.md' }),
    }));
    assert.equal(badExtRes.status, 400);

    const delRes = await handler(new Request('https://example.test/api/writing/images', {
      method: 'DELETE',
      headers: { origin: 'https://example.test', cookie },
      body: JSON.stringify({ image: `/api/writing/images/${encodedSlug}/cover.png` }),
    }));
    assert.equal(delRes.status, 200);
    await assert.rejects(fs.access(path.join(imgDir, 'cover.png')));
  } finally {
    await fs.rm(root, { recursive: true, force: true });
  }
});

test('local uploads cannot overwrite each other and invalid dates leave no article', async () => {
  configure();
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'blog-local-hardening-'));
  let middleware;
  writingDevApi(root).configureServer({ middlewares: { use(_prefix, handler) { middleware = handler; } }, watcher: { emit() {} } });
  const server = http.createServer((req, res) => { req.url = req.url.replace(/^\/api\/writing/, ''); middleware(req, res); });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${server.address().port}`;
  async function post(route, body) { return fetch(`${origin}/api/writing/${route}`, { method: 'POST', headers: { origin, cookie: `${SESSION_COOKIE}=${signSession()}` }, body: JSON.stringify(body) }); }
  try {
    const body = { slug: 'note', dataUrl: 'data:image/png;base64,aW1hZ2U=' };
    const first = await (await post('images', body)).json();
    const second = await (await post('images', body)).json();
    assert.notEqual(first.image, second.image);
    const response = await post('posts', { slug: 'bad', title: 'Bad date', published: '2026-10-02', updated: 'invalid' });
    assert.equal(response.status, 400);
    await assert.rejects(fs.access(path.join(root, 'src/content/posts/bad.md')));
    for (let i = 0; i < 10; i++) assert.equal((await post('auth', {password:'wrong'})).status, 401);
    const limited = await post('auth', {password:'hardening-test-only'});
    assert.equal(limited.status, 429); assert.ok(Number(limited.headers.get('Retry-After')) > 0);
  } finally { await new Promise(resolve => server.close(resolve)); await fs.rm(root, { recursive: true, force: true }); }
});
