/**
 * 内容发布协调器：保存内容后触发一次前台重建，成功才切换线上版本。
 *
 * 为什么需要它：前台文章的 MDX 含 Astro 组件，只能在 Astro/Vite 构建期编译，
 * 无法在请求时为新文件临时编译。因此「保存即可见」通过「保存 → 串行重建 →
 * 原子切换」实现，而不是每次请求实时编译。
 *
 * 并发语义：
 *   - 同一时刻只跑一个构建；
 *   - 构建进行中到达的请求合并为「补跑一次」，不会堆成多次；
 *   - 生产环境用 debounceMs 窗口把连续保存合并成一次构建。
 */
export function createContentBuild({
  publisher,
  debounceMs = 0,
  now = Date.now,
  debounce = ms => new Promise(resolve => setTimeout(resolve, ms)),
} = {}) {
  if (!publisher || typeof publisher.publish !== 'function') {
    throw new Error('createContentBuild 需要 publisher.publish');
  }

  let state = 'idle';
  let queued = false;
  let scheduled = false;
  let version = null;
  let lastSuccessAt = null;
  let lastError = null;
  const waiters = [];

  function settle(result) {
    const pending = waiters.splice(0, waiters.length);
    for (const waiter of pending) waiter(result);
  }

  async function runOnce(reason) {
    state = 'building';
    lastError = null;
    try {
      const published = await publisher.publish({ reason });
      version = published?.version ?? version;
      lastSuccessAt = now();
      return { ok: true, version };
    } catch (error) {
      lastError = String(error?.message || error);
      return { ok: false, error: lastError, version };
    } finally {
      state = 'idle';
    }
  }

  async function loop(reason) {
    try {
      while (waiters.length || queued) {
        queued = false;
        if (debounceMs > 0) {
          // 防抖窗口内显示 queued：此时还没有开始构建，运维不能把它当作已完成
          state = 'queued';
          await debounce(debounceMs);
        }
        settle(await runOnce(reason));
      }
    } finally {
      scheduled = false;
      // 收尾阶段有新请求进来时重新排空，避免等待方永久挂起
      if (waiters.length || queued) schedule(reason);
    }
  }

  function schedule(reason) {
    if (scheduled) return;
    scheduled = true;
    void loop(reason);
  }

  return {
    request(reason = 'manual') {
      return new Promise(resolve => {
        waiters.push(resolve);
        if (state === 'building') queued = true;
        schedule(reason);
      });
    },
    status: () => ({ state, queued, version, lastSuccessAt, lastError }),
  };
}
