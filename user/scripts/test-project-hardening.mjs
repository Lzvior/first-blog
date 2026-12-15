import assert from 'node:assert/strict';
import test, { afterEach, mock } from 'node:test';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import http from 'node:http';
import { mergeGuestbookMessages } from '../src/utils/guestbook-chat.ts';

// 前台加固回归：只保留前端相关用例。
// 后台（内容管理 API / 会话安全 / 登录限流 / 本地开发 API）用例
// 已随 api/ 与 dev/ 抽离到 ../admin 项目的 scripts/test-admin-hardening.mjs。

const originalEnv = { ...process.env };
afterEach(() => { mock.restoreAll(); process.env = { ...originalEnv }; });

test('development search serves the real built index with correct MIME and cannot escape its directory', async () => {
  const { pagefindDev } = await import('../src/lib/pagefind-dev.mjs').catch(() => ({}));
  assert.equal(typeof pagefindDev, 'function');
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'blog-search-preview-'));
  let middleware;
  let server;
  try {
    await fs.mkdir(path.join(root,'dist/pagefind'),{recursive:true});
    await fs.writeFile(path.join(root,'dist/pagefind/pagefind.js'),'export default "actual built index";');
    await fs.writeFile(path.join(root,'private.txt'),'private');
    pagefindDev(root).configureServer({middlewares:{use(_prefix,handler){middleware=handler;}}});
    server=http.createServer((req,res)=>middleware(req,res,()=>{res.statusCode=404;res.end();}));
    await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
    const origin=`http://127.0.0.1:${server.address().port}`;
    const response=await fetch(origin+'/pagefind.js');
    assert.equal(response.status,200); assert.match(response.headers.get('Content-Type'),/javascript/);
    assert.match(await response.text(),/actual built index/);
    assert.equal((await fetch(origin+'/%2e%2e%2f%2e%2e%2fprivate.txt')).status,404);
  } finally { if(server)await new Promise(resolve=>server.close(resolve)); await fs.rm(root,{recursive:true,force:true}); }
});

test('authoritative guestbook refresh removes deleted or no-longer-visible server messages', () => {
  const current = [{ id: 'private', createdAt: 1 }, { id: 'pending', createdAt: 3, localState: 'sending' }];
  assert.deepEqual(mergeGuestbookMessages(current, [{ id: 'public', createdAt: 2 }], { replace: true }).map(message => message.id), ['public', 'pending']);
});

test('share metadata has an absolute cover/default fallback without generating images', async () => {
  const { resolveShareImage } = await import('../src/utils/share-image.ts').catch(() => ({}));
  assert.equal(typeof resolveShareImage, 'function');
  const site = new URL('https://example.test/blog/');
  assert.equal(resolveShareImage({ site, cover: '/cover.jpg', fallback: '/default.jpg' }), 'https://example.test/cover.jpg');
  assert.equal(resolveShareImage({ site, fallback: '/default.jpg' }), 'https://example.test/default.jpg');
  assert.equal(resolveShareImage({ site, cover: 'javascript:alert(1)', fallback: '/default.jpg' }), 'https://example.test/default.jpg');
});

test('password-protected articles expose only explicit public descriptions', async () => {
  const { getPublicPostDescription, getPublicPostHeadings } = await import('../src/utils/public-post-metadata.ts').catch(() => ({}));
  assert.equal(typeof getPublicPostDescription, 'function');
  assert.equal(getPublicPostDescription({ password: 'secret', description: '' }, 'Private body'), '');
  assert.equal(getPublicPostDescription({ password: 'secret', description: 'Public summary' }, 'Private body'), 'Public summary');
  assert.deepEqual(getPublicPostHeadings({ password: 'secret' }, [{ depth: 2, text: 'Private heading', slug: 'private' }]), []);
});
