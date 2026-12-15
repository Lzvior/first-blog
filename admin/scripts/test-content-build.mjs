import assert from 'node:assert/strict';
import test from 'node:test';
import { createContentBuild } from '../api/_lib/content-build.mjs';

function deferred() {
  let resolve;
  const promise = new Promise(res => { resolve = res; });
  return { promise, resolve };
}

function fakePublisher() {
  const published = [];
  let active = 0;
  let maxActive = 0;
  let calls = 0;
  return {
    published,
    get calls() { return calls; },
    get maxActive() { return maxActive; },
    async publish() {
      calls += 1;
      active += 1;
      maxActive = Math.max(maxActive, active);
      try {
        await new Promise(resolve => setTimeout(resolve, 5));
        published.push(1);
        return { version: `v${published.length}` };
      } finally {
        active -= 1;
      }
    },
  };
}

test('a burst of requests never runs builds concurrently and stays bounded', async () => {
  const publisher = fakePublisher();
  const build = createContentBuild({ publisher, debounceMs: 0 });
  const results = await Promise.all([
    build.request('save-1'),
    build.request('save-2'),
    build.request('save-3'),
  ]);
  assert.equal(publisher.maxActive, 1, '构建必须串行');
  assert.ok(publisher.calls <= 2, `三次并发请求最多两次构建，实际 ${publisher.calls}`);
  assert.ok(results.every(result => result.ok), '每个请求都必须拿到结果');
});

test('a request arriving during a build triggers exactly one follow-up build', async () => {
  const publisher = fakePublisher();
  const build = createContentBuild({ publisher, debounceMs: 0 });
  const first = build.request('save-1');
  await new Promise(resolve => setTimeout(resolve, 1));
  assert.equal(build.status().state, 'building');
  const second = build.request('save-2');
  await Promise.all([first, second]);
  assert.equal(publisher.calls, 2, '进行中的构建之后应补跑一次且只补一次');
  assert.equal(publisher.maxActive, 1);
});

test('failed build keeps the previously published version serving', async () => {
  let attempt = 0;
  const build = createContentBuild({
    debounceMs: 0,
    publisher: {
      async publish() {
        attempt += 1;
        if (attempt === 2) throw new Error('build broke');
        return { version: `v${attempt}` };
      },
    },
  });
  assert.equal((await build.request('first')).ok, true);
  const failed = await build.request('second');
  assert.equal(failed.ok, false);
  assert.match(failed.error, /build broke/);
  const status = build.status();
  assert.equal(status.state, 'idle');
  assert.equal(status.version, 'v1', '失败不得切换线上版本');
  assert.match(status.lastError, /build broke/);
});

test('status reports building state and records the success timestamp', async () => {
  const gate = deferred();
  let stateDuringBuild;
  const build = createContentBuild({
    debounceMs: 0,
    now: () => 1000,
    publisher: {
      async publish() {
        stateDuringBuild = build.status();
        await gate.promise;
        return { version: 'v9' };
      },
    },
  });
  const pending = build.request('save');
  await new Promise(resolve => setTimeout(resolve, 5));
  assert.equal(stateDuringBuild.state, 'building');
  gate.resolve();
  await pending;
  const status = build.status();
  assert.equal(status.state, 'idle');
  assert.equal(status.version, 'v9');
  assert.equal(status.lastSuccessAt, 1000);
});

test('status reports queued while the debounce window is still open', async () => {
  const gate = deferred();
  let during = null;
  const build = createContentBuild({
    debounceMs: 30,
    debounce: () => gate.promise,
    publisher: { async publish() { return { version: 'v1' }; } },
  });
  const pending = build.request('save');
  await new Promise(resolve => setTimeout(resolve, 5));
  during = build.status();
  assert.equal(during.state, 'queued', '防抖期间不应显示 idle，否则运维会误判已发布完成');
  gate.resolve();
  await pending;
  assert.equal(build.status().state, 'idle');
  assert.equal(build.status().version, 'v1');
});
