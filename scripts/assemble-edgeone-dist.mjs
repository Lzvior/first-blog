import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(__dirname, '..');

/**
 * EdgeOne 产物装配：前台现在只产出静态站点。
 * 后台（/api/writing 内容管理、/api/friend-status 服务）已抽离到独立项目
 * ../admin 并部署在服务器上；EdgeOne 不再打包云函数。
 * 若需在 EdgeOne 上代理 /api/* 与 /admin/* 到服务器后台，
 * 在 EdgeOne 控制台配置自定义源站/转发规则即可，无需改动本构建。
 */
export async function assembleEdgeOneDist(rootDir = ROOT) {
  const distDir = resolve(rootDir, 'dist');

  await mkdir(distDir, { recursive: true });

  // EdgeOne 运行 Node 产物需要 type: module；纯静态时保持兼容
  await writeFile(
    resolve(distDir, 'package.json'),
    JSON.stringify({ type: 'module' }, null, 2) + '\n',
    'utf8',
  );

  const rootConfig = JSON.parse(
    await readFile(resolve(rootDir, 'edgeone.json'), 'utf8'),
  );
  const {
    buildCommand: _b,
    outputDirectory: _o,
    nodeVersion: _n,
    ...artifactConfig
  } = rootConfig;
  await writeFile(
    resolve(distDir, 'edgeone.json'),
    JSON.stringify(artifactConfig, null, 2) + '\n',
    'utf8',
  );
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await assembleEdgeOneDist();
}
