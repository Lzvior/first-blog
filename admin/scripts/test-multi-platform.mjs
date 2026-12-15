import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createCnbStore } from '../api/_lib/cnb-store.mjs';
import {
  buildSessionInfo,
  resolveStorageConfig,
  resolveStorageProvider,
} from '../api/_lib/repo-config.mjs';
import { handleWritingRequest } from '../api/_lib/writing-handler.mjs';
import { onRequest as edgeOneFriendStatus } from '../platforms/edgeone/cloud-functions/api/friend-status.js';
import { onRequest as edgeOneWriting } from '../platforms/edgeone/cloud-functions/api/writing/[[path]].js';
import worker from '../platforms/cloudflare/worker-src/index.js';

test('resolveStorageProvider selects CNB when CNB env is configured without GitHub', () => {
  assert.equal(resolveStorageProvider({}), 'github');
  assert.equal(
    resolveStorageProvider({ CNB_REPO: 'org/blog', CNB_TOKEN: 'cnb-tok' }),
    'cnb',
  );
  assert.equal(
    resolveStorageProvider({
      WRITING_STORAGE_PROVIDER: 'cnb',
      WRITING_GITHUB_REPO: 'owner/repo',
      GITHUB_TOKEN: 'gh-tok',
      CNB_REPO: 'org/blog',
      CNB_TOKEN: 'cnb-tok',
    }),
    'cnb',
  );
  const cfg = resolveStorageConfig({
    CNB_REPO: 'org/blog',
    CNB_TOKEN: 'cnb-tok',
  });
  assert.equal(cfg.provider, 'cnb');
  assert.equal(cfg.branch, 'main');
  assert.equal(cfg.validRepo, true);
  assert.equal(cfg.tokenReady, true);
  const info = buildSessionInfo({ CNB_REPO: 'org/blog', CNB_TOKEN: 'cnb-tok' });
  assert.equal(info.provider, 'cnb');
  assert.equal(info.repo, 'org/blog');
});

test('createCnbStore reads files and lists markdown recursively via CNB OpenAPI', async () => {
  const CNB_API_BASE = 'https://api.cnb.cool';
  const store = createCnbStore({
    repo: 'org/blog',
    branch: 'main',
    token: 'cnb-secret',
    fetcher: async (url, init) => {
      assert.equal(init.headers.Authorization, 'Bearer cnb-secret');
      if (url.startsWith(`${CNB_API_BASE}/org/blog/-/git/contents/src/content/dynamic?ref=main`)) {
        return Response.json({
          entries: [
            { type: 'blob', name: 'a.md', path: 'src/content/dynamic/a.md' },
            { type: 'tree', name: 'nested', path: 'src/content/dynamic/nested' },
            { type: 'blob', name: 'skip.txt', path: 'src/content/dynamic/skip.txt' },
          ],
        });
      }
      if (url.startsWith(`${CNB_API_BASE}/org/blog/-/git/contents/src/content/dynamic/nested?ref=main`)) {
        return Response.json({
          entries: [
            { type: 'blob', name: 'b.mdx', path: 'src/content/dynamic/nested/b.mdx' },
          ],
        });
      }
      if (url.startsWith(`${CNB_API_BASE}/org/blog/-/git/raw/main/src/content/dynamic/a.md`)) {
        return new Response('hello cnb', { status: 200 });
      }
      return new Response('not found', { status: 404 });
    },
  });

  const files = await store.list('src/content/dynamic');
  assert.deepEqual(files, [
    'src/content/dynamic/a.md',
    'src/content/dynamic/nested/b.mdx',
  ]);
  const read = await store.read('src/content/dynamic/a.md');
  assert.equal(read.source, 'hello cnb');
  assert.match(read.version, /^[a-f0-9]{64}$/);
  assert.equal(await store.read('src/content/dynamic/missing.md'), null);
});

test('Cloudflare worker routes /api/writing/* to handleWritingRequest with env', async () => {
  const res = await worker.fetch(
    new Request('https://blog.example/api/writing/auth', {
      method: 'POST',
      headers: {
        origin: 'https://blog.example',
        'content-type': 'application/json',
      },
      body: JSON.stringify({ password: 'secret' }),
    }),
    {
      WRITING_PASSWORD: 'secret',
      CNB_REPO: 'org/blog',
      CNB_TOKEN: 'cnb-tok',
      ASSETS: {
        fetch() {
          assert.fail('API route must not fall through to ASSETS');
        },
      },
    },
  );
  assert.equal(res.status, 200);
  const data = await res.json();
  assert.equal(data.authenticated, true);
  assert.equal(data.provider, 'cnb');
  assert.equal(data.repo, 'org/blog');
});

test('EdgeOne cloud-functions adapters handle writing and friend-status', async () => {
  const writingRes = await edgeOneWriting({
    request: new Request('https://blog.example/api/writing/session', {
      method: 'GET',
    }),
    env: { WRITING_PASSWORD: 'secret' },
    params: { path: ['session'] },
  });
  assert.equal(writingRes.status, 401);

  const friendRes = await edgeOneFriendStatus({
    request: new Request('https://blog.example/api/friend-status', {
      method: 'POST',
    }),
    env: {},
  });
  assert.equal(friendRes.status, 405);
});

test('handleWritingRequest rejects missing CNB_TOKEN with CNB-specific error', async () => {
  const auth = await handleWritingRequest(
    new Request('https://blog.example/api/writing/auth', {
      method: 'POST',
      headers: { origin: 'https://blog.example' },
      body: JSON.stringify({ password: 'pw' }),
    }),
    {
      WRITING_PASSWORD: 'pw',
      CNB_REPO: 'org/blog',
    },
  );
  assert.equal(auth.status, 200);
  const cookie = auth.headers.get('set-cookie').split(';')[0];

  const list = await handleWritingRequest(
    new Request('https://blog.example/api/writing/posts', {
      method: 'GET',
      headers: { cookie },
    }),
    {
      WRITING_PASSWORD: 'pw',
      CNB_REPO: 'org/blog',
    },
  );
  assert.equal(list.status, 500);
  const data = await list.json();
  assert.match(data.error, /CNB_TOKEN/);
});
