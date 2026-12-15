import assert from 'node:assert/strict';
import path from 'node:path';
import test from 'node:test';
import { pathToFileURL } from 'node:url';
import {
  collectionBase,
  resolveContentRoot,
  resolveSpecifierPath,
  rewriteDataImport,
  uploadsRoot,
} from '../scripts/lib/content-root.mjs';

const SERVER_ROOT = '/var/lib/blog-data';

test('without CONTENT_ROOT the site keeps reading the repository layout', () => {
  assert.equal(resolveContentRoot({}), '');
  assert.equal(collectionBase('posts', {}), './src/content/posts');
  assert.equal(collectionBase('life', {}), './src/content/life');
  assert.equal(uploadsRoot({}), './public/uploads');
  assert.equal(rewriteDataImport('/repo/src/data/friends.json', {}), null);
});

test('CONTENT_ROOT redirects collections to the persistent server data directory', () => {
  const env = { CONTENT_ROOT: `${SERVER_ROOT}/` };
  assert.equal(resolveContentRoot(env), SERVER_ROOT);
  // 集合 base 必须是 file:// URL（Astro 用 new URL(base, root) 解析）
  assert.equal(
    collectionBase('posts', env),
    pathToFileURL(path.join(SERVER_ROOT, 'src', 'content', 'posts')).href,
  );
  assert.equal(
    collectionBase('dynamic', env),
    pathToFileURL(path.join(SERVER_ROOT, 'src', 'content', 'dynamic')).href,
  );
  assert.equal(uploadsRoot(env), path.join(SERVER_ROOT, 'public', 'uploads'));
});

test('data JSON imports are redirected only when they live under src/data', () => {
  const env = { CONTENT_ROOT: SERVER_ROOT };
  assert.equal(
    rewriteDataImport('/repo/src/data/friends.json', env),
    path.join(SERVER_ROOT, 'src', 'data', 'friends.json'),
  );
  assert.equal(
    rewriteDataImport('/repo/src/data/life/schedules.json', env),
    path.join(SERVER_ROOT, 'src', 'data', 'life', 'schedules.json'),
  );
  assert.equal(rewriteDataImport('/repo/src/utils/foo.ts', env), null);
  assert.equal(rewriteDataImport('/repo/src/data/friends.json', {}), null);
});

test('unknown collection names are rejected instead of silently reading the repo', () => {
  assert.throws(() => collectionBase('nope', { CONTENT_ROOT: '/data' }), /未知的内容集合/);
});

test('alias, relative and bare specifiers resolve before the data rewrite', () => {
  const srcDir = path.resolve('/repo/src');
  assert.equal(
    resolveSpecifierPath('@/data/schedules.json', { srcDir }),
    path.join(srcDir, 'data', 'schedules.json'),
  );
  assert.equal(
    resolveSpecifierPath('../data/feeds.json', { importer: path.join(srcDir, 'config', 'pengyouConfig.ts') }),
    path.join(srcDir, 'data', 'feeds.json'),
  );
  assert.equal(resolveSpecifierPath('astro:content', { srcDir }), null);
  assert.equal(resolveSpecifierPath('some-package', { srcDir }), null);
});

test('windows style roots keep using the platform separator', () => {
  const env = { CONTENT_ROOT: 'D:\\srv\\blog-data' };
  assert.equal(
    collectionBase('posts', env),
    pathToFileURL(path.join('D:\\srv\\blog-data', 'src', 'content', 'posts')).href,
  );
});
