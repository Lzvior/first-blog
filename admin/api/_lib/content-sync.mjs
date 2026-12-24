import fs from 'node:fs/promises';
import path from 'node:path';

const MAX_FILES = 2000;
const MAX_TOTAL_BYTES = 80 * 1024 * 1024;
// 申请队列含访客邮箱等信息，仅留服务器，不推送到公开仓库
const EXCLUDED_DATA_FILES = new Set(['friend-applications.json']);

export async function collectServerContent(env = process.env) {
  const root = String(env.WRITING_SERVER_ROOT || env.CONTENT_ROOT || '').trim();
  if (!root) throw Object.assign(new Error('未配置服务器数据目录（WRITING_SERVER_ROOT）'), { status: 500 });
  const base = path.resolve(root);
  const entries = [];
  let totalBytes = 0;

  async function walk(relDir, { topOnly = false, filter = null } = {}) {
    const absDir = path.join(base, relDir);
    let items;
    try {
      items = await fs.readdir(absDir, { withFileTypes: true });
    } catch (error) {
      if (error?.code === 'ENOENT') return;
      throw error;
    }
    for (const item of items) {
      if (item.name.startsWith('.')) continue;
      const rel = `${relDir}/${item.name}`.replace(/\\/g, '/');
      if (item.isDirectory() && !topOnly) {
        if (item.name !== 'node_modules') await walk(rel);
      } else if (item.isFile() && (!filter || filter(rel, item.name))) {
        const abs = path.join(base, rel);
        const stat = await fs.lstat(abs);
        if (!stat.isFile()) continue;
        totalBytes += stat.size;
        if (entries.length >= MAX_FILES || totalBytes > MAX_TOTAL_BYTES) {
          throw Object.assign(new Error('待同步文件过多或过大，请分批整理后再同步'), { status: 413 });
        }
        entries.push({ file: rel, bytes: await fs.readFile(abs) });
      }
    }
  }

  await walk('src/content');
  await walk('src/data', {
    topOnly: true,
    filter: (_rel, name) => name.endsWith('.json') && !EXCLUDED_DATA_FILES.has(name),
  });
  await walk('public/uploads');
  await walk('public/gallery');

  return { entries: entries.sort((a, b) => a.file.localeCompare(b.file)), root: base };
}

export async function syncServerContentToRemote(env, { provider, remoteStore }) {
  const { entries } = await collectServerContent(env);
  if (!entries.length) throw Object.assign(new Error('服务器上暂无可同步的内容文件'), { status: 400 });
  const prefix = String(env.WRITING_REPO_PREFIX || '').trim().replace(/^\/+|\/+$/g, '');
  const remoteEntries = entries.map(entry => ({
    file: prefix ? `${prefix}/${entry.file}` : entry.file,
    bytes: entry.bytes,
  }));
  const saved = await remoteStore.writeBatch(
    remoteEntries,
    `同步服务器内容：${entries.length} 个文件（${provider}）`,
  );
  return {
    ok: true,
    provider,
    count: entries.length,
    commit: saved?.commit || null,
  };
}
