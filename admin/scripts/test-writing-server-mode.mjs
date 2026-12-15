import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import test, { afterEach, mock } from 'node:test';
import { handleWritingRequest } from '../api/_lib/writing-handler.mjs';

const originalEnv = { ...process.env };
afterEach(() => {
  mock.restoreAll();
  process.env = { ...originalEnv };
});

async function login(env) {
  const response = await handleWritingRequest(new Request('https://admin.example.test/api/writing/auth', {
    method: 'POST',
    headers: { origin: 'https://admin.example.test' },
    body: JSON.stringify({ password: 'server-test-password' }),
  }), env);
  assert.equal(response.status, 200);
  return response.headers.get('set-cookie').split(';')[0];
}

async function invoke(route, { method = 'GET', cookie, body, env }) {
  return handleWritingRequest(new Request(`https://admin.example.test/api/writing/${route}`, {
    method,
    headers: {
      origin: 'https://admin.example.test',
      ...(cookie ? { cookie } : {}),
    },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  }), env);
}

test('server deployment creates and lists posts from the server filesystem without GitHub', async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'blog-api-server-'));
  const env = {
    WRITING_PASSWORD: 'server-test-password',
    WRITING_STORAGE_MODE: 'server',
    WRITING_SERVER_ROOT: root,
  };
  mock.method(globalThis, 'fetch', () => { assert.fail('server-only mode must not contact GitHub'); });
  try {
    const cookie = await login(env);
    const session = await invoke('session', { cookie, env });
    const sessionBody = await session.json();
    assert.equal(sessionBody.storage, 'server');
    assert.equal(sessionBody.mirror, null);
    const created = await invoke('posts', {
      method: 'POST', cookie, env,
      body: { slug: 'server-post', title: 'Server post', published: '2026-12-15', content: '# From disk' },
    });
    const createdText = await created.text();
    assert.equal(created.status, 200, createdText);
    const createdBody = JSON.parse(createdText);
    assert.ok(createdBody.version);
    const file = path.join(root, 'src/content/posts/server-post.md');
    assert.match(await fs.readFile(file, 'utf8'), /# From disk/);

    const listed = await invoke('posts', { cookie, env });
    assert.equal(listed.status, 200);
    const listBody = await listed.json();
    assert.equal(listBody.posts[0].title, 'Server post');
    assert.equal(listBody.storage, 'server');
  } finally {
    await fs.rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
});

test('session cookie follows the request protocol for temporary HTTP and production HTTPS', async () => {
  const env = { WRITING_PASSWORD: 'server-test-password' };
  for (const protocol of ['http', 'https']) {
    const origin = `${protocol}://admin.example.test`;
    const response = await handleWritingRequest(new Request(`${origin}/api/writing/auth`, {
      method: 'POST',
      headers: { origin },
      body: JSON.stringify({ password: 'server-test-password' }),
    }), env);
    assert.equal(response.status, 200);
    const cookie = response.headers.get('set-cookie');
    assert.equal(cookie.includes('; Secure'), protocol === 'https');
  }
});

test('server API reports mirror failure while retaining the saved post', async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'blog-api-mirror-failure-'));
  const env = {
    WRITING_PASSWORD: 'server-test-password',
    WRITING_STORAGE_MODE: 'server',
    WRITING_SERVER_ROOT: root,
    WRITING_REPO_MIRROR: 'github',
    WRITING_GITHUB_REPO: 'owner/blog',
    WRITING_GITHUB_BRANCH: 'main',
    GITHUB_TOKEN: 'mirror-test-token',
  };
  mock.method(globalThis, 'fetch', async () => Response.json({ message: 'upstream unavailable' }, { status: 503 }));
  try {
    const cookie = await login(env);
    const created = await invoke('posts', {
      method: 'POST', cookie, env,
      body: { slug: 'kept-post', title: 'Kept post', published: '2026-12-15', content: '# Keep local' },
    });
    assert.equal(created.status, 200);
    const body = await created.json();
    assert.equal(body.ok, true);
    assert.equal(body.mirror.ok, false);
    assert.match(await fs.readFile(path.join(root, 'src/content/posts/kept-post.md'), 'utf8'), /# Keep local/);
  } finally {
    await fs.rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
});
