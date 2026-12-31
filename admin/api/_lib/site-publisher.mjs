import fs from 'node:fs/promises';
import path from 'node:path';
import { randomUUID } from 'node:crypto';

/**
 * 前台发布器：把一次构建产物发布到版本目录，并用 current 符号链接原子切换。
 *
 * 设计要点：
 *   - 构建写到 releases/<version>，此时线上仍指向旧版本；
 *   - 构建成功后原子替换 current 链接，失败则删除本次半成品并保留旧版本；
 *   - 只保留最近 keep 个版本，供快速回滚。
 */
export function createSitePublisher({
  releasesDir,
  currentLink,
  build,
  keep = 3,
} = {}) {
  if (!releasesDir) throw new Error('createSitePublisher 需要 releasesDir');
  if (!currentLink) throw new Error('createSitePublisher 需要 currentLink');
  if (typeof build !== 'function') throw new Error('createSitePublisher 需要 build 函数');

  let sequence = 0;

  async function swapCurrent(target) {
    const temporary = `${currentLink}.${process.pid}.${Date.now()}.tmp`;
    await fs.rm(temporary, { recursive: true, force: true });
    // Windows 创建目录符号链接需要管理员权限，junction 不需要；Linux 用默认 dir
    await fs.symlink(target, temporary, process.platform === 'win32' ? 'junction' : 'dir');
    try {
      // POSIX 上 rename 覆盖既有链接是原子的
      await fs.rename(temporary, currentLink);
    } catch {
      // Windows 不允许 rename 覆盖既有 junction：先摘链接再改名（极短窗口）
      await fs.unlink(currentLink).catch(error => {
        if (error.code !== 'ENOENT') throw error;
      });
      await fs.rename(temporary, currentLink);
    }
  }

  async function prune() {
    const entries = await fs.readdir(releasesDir, { withFileTypes: true }).catch(() => []);
    const directories = await Promise.all(
      entries
        .filter(entry => entry.isDirectory())
        .map(async entry => ({
          name: entry.name,
          mtimeMs: (await fs.stat(path.join(releasesDir, entry.name))).mtimeMs,
        })),
    );
    // 当前线上版本不可被清理；旧版本按目录时间排序，不能按版本名字典序
    // （build-* 会排在 manual-* 前面，之前因此把刚发布的 build 当成最旧版本删掉）。
    const active = await fs.readlink(currentLink).catch(() => '');
    const activeName = active ? path.basename(path.resolve(releasesDir, active)) : '';
    const excess = Math.max(0, directories.length - Math.max(1, keep));
    if (!excess) return;
    const stale = directories
      .filter(entry => entry.name !== activeName)
      .sort((a, b) => a.mtimeMs - b.mtimeMs || a.name.localeCompare(b.name))
      .slice(0, excess);
    for (const { name } of stale) {
      await fs.rm(path.join(releasesDir, name), { recursive: true, force: true });
    }
  }

  return {
    async publish({ reason = 'manual' } = {}) {
      sequence += 1;
      const stamp = new Date().toISOString().replace(/[:.]/g, '-');
      const fallbackVersion = `build-${stamp}-${sequence}-${randomUUID().slice(0, 6)}`;
      const target = path.join(releasesDir, fallbackVersion);
      await fs.mkdir(target, { recursive: true });
      let version = fallbackVersion;
      try {
        const built = await build(target, { reason });
        if (built?.version) version = String(built.version);
        if (version !== fallbackVersion) {
          // 构建器返回了自定义版本号：把产物目录改成该名字，保持目录与版本一致
          const renamed = path.join(releasesDir, version);
          await fs.rm(renamed, { recursive: true, force: true });
          await fs.rename(target, renamed);
          await swapCurrent(renamed);
        } else {
          await swapCurrent(target);
        }
        await prune();
        return { version, path: path.join(releasesDir, version) };
      } catch (error) {
        await fs.rm(target, { recursive: true, force: true });
        throw error;
      }
    },
    async current() {
      const link = await fs.readlink(currentLink).catch(() => null);
      return link ? path.resolve(link) : null;
    },
  };
}
