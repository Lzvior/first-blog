import { createLocalStore } from './content-management.mjs';

function normalizePrefix(value) {
  return String(value || '').trim().replace(/^\/+|\/+$/g, '');
}

function prefixedStore(store, prefix) {
  prefix = normalizePrefix(prefix);
  if (!prefix) return store;
  const remoteFile = file => `${prefix}/${file}`;
  return {
    read: file => store.read(remoteFile(file)),
    // 二进制读取随 read 一起透传，图片预览依赖它。
    readBinary: file => store.readBinary(remoteFile(file)),
    async list(directory) {
      const files = await store.list(remoteFile(directory));
      return files
        .filter(file => file.startsWith(`${prefix}/`))
        .map(file => file.slice(prefix.length + 1));
    },
    write: (file, bytes, expected, ...rest) =>
      store.write(remoteFile(file), bytes, expected, ...rest),
    ...(store.writeBatch
      ? {
          writeBatch: (entries, message) =>
            store.writeBatch(
              entries.map(entry => ({ ...entry, file: remoteFile(entry.file) })),
              message,
            ),
        }
      : {}),
  };
}

function savedResult(saved) {
  return saved && typeof saved === 'object' ? saved : { version: saved || '' };
}

function objectResultStore(store) {
  return {
    read: store.read,
    readBinary: store.readBinary,
    list: store.list,
    async write(...args) {
      return savedResult(await store.write(...args));
    },
  };
}

function mirroredStore(primary, mirror, provider) {
  return {
    read: file => primary.read(file),
    readBinary: file => primary.readBinary(file),
    list: directory => primary.list(directory),
    async write(file, bytes, expected, ...rest) {
      const saved = savedResult(await primary.write(file, bytes, expected, ...rest));
      try {
        // 本地版本是内容 SHA-256，不能当作 GitHub/CNB 的远端版本。
        // 镜像前重新读取远端版本，服务器内容始终为主，冲突只报告、不回滚。
        const remote = await mirror.read(file);
        if (bytes === null && !remote) {
          return { ...saved, mirror: { ok: true, provider, skipped: true } };
        }
        const mirrored = savedResult(
          await mirror.write(file, bytes, remote?.version || null, ...rest),
        );
        return {
          ...saved,
          commit: mirrored.commit,
          mirror: { ok: true, provider, commit: mirrored.commit },
        };
      } catch (error) {
        return {
          ...saved,
          mirror: {
            ok: false,
            provider,
            error: String(error?.message || '仓库同步失败'),
          },
        };
      }
    },
  };
}

export async function createWritingStore(env = process.env, { remoteStore } = {}) {
  const mode = String(env.WRITING_STORAGE_MODE || 'repo').trim().toLowerCase() === 'server'
    ? 'server'
    : 'repo';
  const remote = remoteStore
    ? prefixedStore(remoteStore, env.WRITING_REPO_PREFIX)
    : null;

  if (mode === 'repo') {
    if (!remote) throw new Error('仓库存储模式需要远程存储适配器');
    return { store: remote, mode, mirror: null };
  }

  const root = String(env.WRITING_SERVER_ROOT || '').trim();
  if (!root) throw new Error('服务器存储模式需要 WRITING_SERVER_ROOT');
  const primary = objectResultStore(createLocalStore(root));
  const mirrorProvider = String(env.WRITING_REPO_MIRROR || '').trim().toLowerCase();
  const mirrorEnabled = mirrorProvider && !['0', 'none', 'off', 'false'].includes(mirrorProvider);
  if (!mirrorEnabled) return { store: primary, mode, mirror: null };
  if (!remote) throw new Error('服务器镜像模式需要远程存储适配器');
  return {
    store: mirroredStore(primary, remote, mirrorProvider),
    mode,
    mirror: mirrorProvider,
  };
}
