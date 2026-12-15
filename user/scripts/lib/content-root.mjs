import path from 'node:path';
import { pathToFileURL } from 'node:url';

/**
 * 内容根解析：决定前台构建时从哪里读取文章与数据。
 *
 * 不设置 CONTENT_ROOT 时沿用仓库内布局（EdgeOne / Cloudflare / Vercel 的静态部署）；
 * 设置后改为读取服务器持久化目录（服务器部署）。数据目录刻意镜像仓库布局，
 * 这样后台的本地存储路径无需任何映射即可直接写入，目录结构约定：
 *
 *   <CONTENT_ROOT>/src/content/{posts,spec,dynamic,life}
 *   <CONTENT_ROOT>/src/data/*.json
 *   <CONTENT_ROOT>/public/uploads/...
 */
const COLLECTIONS = new Set(['posts', 'spec', 'dynamic', 'life']);
const DATA_SEGMENT = `${path.sep}src${path.sep}data${path.sep}`;

export function resolveContentRoot(env = process.env) {
  const raw = String(env.CONTENT_ROOT || '').trim();
  if (!raw) return '';
  return raw.replace(/[/\\]+$/, '');
}

export function collectionBase(kind, env = process.env) {
  if (!COLLECTIONS.has(kind)) throw new Error(`未知的内容集合: ${kind}`);
  const root = resolveContentRoot(env);
  // Astro 的 glob loader 用 new URL(base, root) 解析 base：
  // 绝对路径必须给 file:// URL，否则 Windows 盘符会被当成非法 URL。
  return root
    ? pathToFileURL(path.join(root, 'src', 'content', kind)).href
    : `./src/content/${kind}`;
}

export function uploadsRoot(env = process.env) {
  const root = resolveContentRoot(env);
  return root ? path.join(root, 'public', 'uploads') : './public/uploads';
}

/**
 * 把 `.../src/data/xxx.json` 重定向到 `<CONTENT_ROOT>/data/xxx.json`。
 * 只在设置了 CONTENT_ROOT 且路径确实位于 src/data 下时生效，返回 null 表示不处理。
 */
export function rewriteDataImport(specifier, env = process.env) {
  const root = resolveContentRoot(env);
  if (!root) return null;
  const normalized = String(specifier || '').replace(/\\/g, '/');
  const marker = '/src/data/';
  const index = normalized.lastIndexOf(marker);
  if (index === -1) return null;
  const relative = normalized.slice(index + marker.length);
  if (!relative) return null;
  return path.join(root, 'src', 'data', ...relative.split('/'));
}

/**
 * 把 import 说明符解析成绝对路径，供 Vite 插件判断是否位于 src/data。
 * 支持相对路径、项目内 `@/...` 别名和绝对路径；其它（含 node_modules）返回 null。
 */
export function resolveSpecifierPath(specifier, { importer, srcDir } = {}) {
  const value = String(specifier || '');
  if (!value) return null;
  if (value.startsWith('@/')) {
    if (!srcDir) return null;
    return path.join(srcDir, ...value.slice(2).split('/'));
  }
  if (value.startsWith('/')) return value;
  if (value.startsWith('.')) {
    if (!importer) return null;
    return path.resolve(path.dirname(importer), value);
  }
  return null;
}
