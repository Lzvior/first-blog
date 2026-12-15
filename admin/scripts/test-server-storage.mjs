import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { createWritingStore } from '../api/_lib/storage.mjs';

function memoryRemote() {
  const files = new Map();
  const writes = [];
  return {
    writes,
    files,
    async read(file) {
      const source = files.get(file);
      return source === undefined ? null : { source, version: `remote-${files.get(file)}` };
    },
    async list(prefix) {
      return [...files.keys()].filter(file => file.startsWith(`${prefix}/`)).sort();
    },
    async write(file, bytes, expected) {
      writes.push({ file, bytes: bytes === null ? null : Buffer.from(bytes).toString('utf8'), expected });
      if (bytes === null) files.delete(file);
      else files.set(file, Buffer.from(bytes).toString('utf8'));
      return { version: `remote-v${writes.length}`, commit: { url: `https://example.test/${writes.length}` } };
    },
  };
}

test('server mode persists content below the independent server root', async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'blog-server-store-'));
  try {
    const { store, mode } = await createWritingStore({
      WRITING_STORAGE_MODE: 'server',
      WRITING_SERVER_ROOT: root,
    });
    assert.equal(mode, 'server');
    const saved = await store.write('src/content/posts/server.md', Buffer.from('# Server'), null);
    assert.ok(saved.version);
    assert.equal(await fs.readFile(path.join(root, 'src/content/posts/server.md'), 'utf8'), '# Server');
    assert.deepEqual(await store.list('src/content/posts'), ['src/content/posts/server.md']);
  } finally {
    await fs.rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
});

test('server mirror writes the repository below its deployment prefix without deleting local data', async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'blog-server-mirror-'));
  const remote = memoryRemote();
  try {
    const { store } = await createWritingStore({
      WRITING_STORAGE_MODE: 'server',
      WRITING_SERVER_ROOT: root,
      WRITING_REPO_MIRROR: 'github',
      WRITING_REPO_PREFIX: 'user',
    }, { remoteStore: remote });
    const saved = await store.write('src/content/posts/mirrored.md', Buffer.from('# Mirrored'), null);
    assert.equal(saved.mirror.ok, true);
    assert.equal(remote.writes[0].file, 'user/src/content/posts/mirrored.md');
    assert.equal(await fs.readFile(path.join(root, 'src/content/posts/mirrored.md'), 'utf8'), '# Mirrored');
    assert.equal((await store.read('src/content/posts/mirrored.md')).source, '# Mirrored');
  } finally {
    await fs.rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
});

test('mirror failure is reported without rolling back the server write', async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'blog-server-mirror-failure-'));
  const remote = memoryRemote();
  remote.read = async () => { throw new Error('upstream unavailable'); };
  try {
    const { store } = await createWritingStore({
      WRITING_STORAGE_MODE: 'server',
      WRITING_SERVER_ROOT: root,
      WRITING_REPO_MIRROR: 'github',
    }, { remoteStore: remote });
    const saved = await store.write('src/content/posts/kept.md', Buffer.from('# Kept'), null);
    assert.equal(saved.mirror.ok, false);
    assert.match(saved.mirror.error, /upstream unavailable/);
    assert.equal(await fs.readFile(path.join(root, 'src/content/posts/kept.md'), 'utf8'), '# Kept');
  } finally {
    await fs.rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
});

test('repository mode writes only the selected remote store', async () => {
  const remote = memoryRemote();
  const { store, mode } = await createWritingStore({
    WRITING_STORAGE_MODE: 'repo',
    WRITING_REPO_PREFIX: 'user',
  }, { remoteStore: remote });
  assert.equal(mode, 'repo');
  await store.write('src/data/feeds.json', Buffer.from('[]'), null);
  assert.equal(remote.writes[0].file, 'user/src/data/feeds.json');
});
