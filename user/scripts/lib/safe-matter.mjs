import matter from 'gray-matter';

// Content is data: gray-matter's built-in JavaScript aliases must never run.
// 本地内容工具（new-post / post-loader）使用的安全 frontmatter 解析；
// 与 ../admin/api/_lib/safe-matter.mjs 保持同源，修改时两边同步。
export default function safeMatter(source) {
  const text = Buffer.isBuffer(source) ? source.toString('utf8') : String(source);
  const header = /^\uFEFF?---([^\r\n]*)/.exec(text);
  const language = header?.[1].trim().toLowerCase() || 'yaml';
  if (!['yaml', 'yml', 'json'].includes(language)) throw new Error('Frontmatter 仅支持 YAML 或 JSON');
  return matter(text, { language: language === 'yml' ? 'yaml' : language, engines: {
    js: () => { throw new Error('JavaScript Frontmatter is disabled'); },
    javascript: () => { throw new Error('JavaScript Frontmatter is disabled'); },
  } });
}

safeMatter.stringify = (content, data) => matter.stringify(content, data, { language: 'yaml' });
