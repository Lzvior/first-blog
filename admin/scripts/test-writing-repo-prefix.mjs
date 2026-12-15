import assert from 'node:assert/strict';
import test, { afterEach, mock } from 'node:test';
import { handleWritingRequest } from '../api/_lib/writing-handler.mjs';
import { SESSION_COOKIE, signSession } from '../api/_lib/writing-session.mjs';

const originalEnv = { ...process.env };
afterEach(() => {
  mock.restoreAll();
  process.env = { ...originalEnv };
});

const env = {
  WRITING_PASSWORD: 'prefix-test-password',
  WRITING_GITHUB_REPO: 'owner/blog',
  WRITING_GITHUB_BRANCH: 'main',
  WRITING_REPO_PREFIX: 'user',
  GITHUB_TOKEN: 'prefix-test-token',
};

function invoke(route) {
  return handleWritingRequest(new Request(`https://admin.example.test/api/writing/${route}`, {
    headers: { cookie: `${SESSION_COOKIE}=${signSession(env)}` },
  }), env);
}

test('repository post listing and content reads stay inside the user deployment root', async () => {
  const requested = [];
  mock.method(globalThis, 'fetch', async (url, init) => {
    requested.push(String(url));
    if (String(url).includes('/git/trees/')) {
      return Response.json({ tree: [
        { type: 'blob', path: 'user/src/content/posts/inside.md' },
        { type: 'blob', path: 'src/content/posts/outside.md' },
      ] });
    }
    if (String(url).includes('/contents/user/src/content/posts/inside.md')) {
      return Response.json({
        type: 'file', sha: 'inside-v1', size: 64,
        content: Buffer.from('---\ntitle: Inside\npublished: 2026-12-15\n---\nbody').toString('base64'),
      });
    }
    if (String(url).includes('/contents/user/src/data/feeds.json')) {
      return Response.json({ type: 'file', sha: 'feeds-v1', size: 2, content: Buffer.from('[]').toString('base64') });
    }
    return Response.json({ message: `unexpected ${init?.method || 'GET'} ${url}` }, { status: 404 });
  });

  const posts = await invoke('posts');
  const postsText = await posts.text();
  assert.equal(posts.status, 200, postsText);
  const body = JSON.parse(postsText);
  assert.deepEqual(body.posts.map(post => post.file), ['inside.md']);

  const feeds = await invoke('content/feeds');
  assert.equal(feeds.status, 200);
  assert.equal((await feeds.json()).version, 'feeds-v1');
  assert.ok(requested.every(url => !url.includes('/contents/src/')));
});
