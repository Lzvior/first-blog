import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { createSitePublisher } from '../api/_lib/site-publisher.mjs';

async function workspace() {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'blog-publisher-'));
  const releases = path.join(root, 'releases');
  await fs.mkdir(releases, { recursive: true });
  return { root, releases, current: path.join(root, 'current') };
}

test('successful build publishes a new version and points current at it', async () => {
  const dirs = await workspace();
  const publisher = createSitePublisher({
    releasesDir: dirs.releases,
    currentLink: dirs.current,
    keep: 3,
    build: async outputDir => {
      await fs.mkdir(outputDir, { recursive: true });
      await fs.writeFile(path.join(outputDir, 'index.html'), 'hello');
      return { version: 'v-test-1' };
    },
  });
  try {
    const result = await publisher.publish({ reason: 'save' });
    assert.equal(result.version, 'v-test-1');
    const served = await fs.readFile(path.join(dirs.current, 'index.html'), 'utf8');
    assert.equal(served, 'hello');
  } finally {
    await fs.rm(dirs.root, { recursive: true, force: true });
  }
});

test('failed build keeps the previous release serving and cleans the failed output', async () => {
  const dirs = await workspace();
  let calls = 0;
  const publisher = createSitePublisher({
    releasesDir: dirs.releases,
    currentLink: dirs.current,
    keep: 3,
    build: async outputDir => {
      calls += 1;
      if (calls === 2) {
        await fs.mkdir(outputDir, { recursive: true });
        await fs.writeFile(path.join(outputDir, 'partial.html'), 'broken');
        throw new Error('astro build failed');
      }
      await fs.mkdir(outputDir, { recursive: true });
      await fs.writeFile(path.join(outputDir, 'index.html'), 'good');
      return { version: `v-test-${calls}` };
    },
  });
  try {
    await publisher.publish({ reason: 'first' });
    await assert.rejects(() => publisher.publish({ reason: 'second' }), /astro build failed/);
    assert.equal(await fs.readFile(path.join(dirs.current, 'index.html'), 'utf8'), 'good');
    const releases = await fs.readdir(dirs.releases);
    assert.equal(releases.length, 1, '失败产物必须清理，不能残留');
  } finally {
    await fs.rm(dirs.root, { recursive: true, force: true });
  }
});

test('only the most recent releases are retained', async () => {
  const dirs = await workspace();
  let calls = 0;
  const publisher = createSitePublisher({
    releasesDir: dirs.releases,
    currentLink: dirs.current,
    keep: 2,
    build: async outputDir => {
      calls += 1;
      await fs.mkdir(outputDir, { recursive: true });
      await fs.writeFile(path.join(outputDir, 'index.html'), `v${calls}`);
      return { version: `v-test-${calls}` };
    },
  });
  try {
    for (let index = 0; index < 4; index += 1) await publisher.publish({ reason: `save-${index}` });
    const releases = (await fs.readdir(dirs.releases)).sort();
    assert.equal(releases.length, 2, `应只保留 2 个版本，实际 ${releases.join(',')}`);
    assert.equal(await fs.readFile(path.join(dirs.current, 'index.html'), 'utf8'), 'v4');
  } finally {
    await fs.rm(dirs.root, { recursive: true, force: true });
  }
});
