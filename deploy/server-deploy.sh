#!/usr/bin/env bash
# 服务器部署/升级脚本（幂等）。在仓库根执行：bash deploy/server-deploy.sh <源码包路径>
#
# 前提：目标机已安装 node 22（/opt/firefly-node/bin）、pnpm（/opt/pnpm）、nginx，
# 且存在 /etc/blog-admin.env（含 WRITING_PASSWORD_HASH 等凭据）。
# 数据目录 /var/lib/blog-data 不会被本脚本删除或覆盖。
set -euo pipefail

ARCHIVE="${1:-}"
if [ -z "$ARCHIVE" ] || [ ! -f "$ARCHIVE" ]; then
  echo "用法: $0 <源码包 tar.gz>" >&2
  exit 1
fi

export PATH="/opt/firefly-node/bin:/opt/pnpm:/usr/local/bin:/usr/bin:/bin"
export HOME_FOR_BUILD=/var/lib/blog-admin

echo '=== 1. 解包代码（数据目录不受影响） ==='
mkdir -p /opt/blog
rm -rf /opt/blog/user.next /opt/blog/admin.next
mkdir -p /opt/blog/user.next /opt/blog/admin.next
tar -xzf "$ARCHIVE" -C /tmp/blog-src-extract --one-top-level 2>/dev/null || {
  rm -rf /tmp/blog-src-extract && mkdir -p /tmp/blog-src-extract
  tar -xzf "$ARCHIVE" -C /tmp/blog-src-extract
}
cp -a /tmp/blog-src-extract/user/. /opt/blog/user.next/
cp -a /tmp/blog-src-extract/admin/. /opt/blog/admin.next/
rm -rf /tmp/blog-src-extract

echo '=== 2. 安装依赖 ==='
(cd /opt/blog/user.next && pnpm install --frozen-lockfile --prod=false >/dev/null 2>&1)
(cd /opt/blog/admin.next && pnpm install --frozen-lockfile >/dev/null 2>&1)

echo '=== 3. 构建后台界面 ==='
(cd /opt/blog/admin.next && pnpm build >/dev/null 2>&1)

echo '=== 4. 切换代码版本 ==='
mv /opt/blog/user /opt/blog/user.prev 2>/dev/null || true
mv /opt/blog/admin /opt/blog/admin.prev 2>/dev/null || true
mv /opt/blog/user.next /opt/blog/user
mv /opt/blog/admin.next /opt/blog/admin
chown blog-admin:blog-admin /opt/blog
chown -R blog-admin:blog-admin /opt/blog/user /opt/blog/admin

echo '=== 5. 目录与权限（nginx 需要 o+rx） ==='
mkdir -p /var/lib/blog-data/releases /var/lib/blog-data/src /var/lib/blog-data/public/uploads
chown -R blog-admin:blog-admin /var/lib/blog-data
chmod 755 /opt/blog /var/lib/blog-data /var/lib/blog-data/public /var/lib/blog-data/public/uploads
chmod -R a+rX /var/lib/blog-data/releases

echo '=== 6. 重启服务 ==='
systemctl daemon-reload
systemctl restart blog-admin
sleep 3
systemctl is-active blog-admin

echo '=== 7. 健康检查 ==='
curl -fsS http://127.0.0.1:8788/healthz && echo
curl -s -o /dev/null -w 'front=%{http_code}\n' http://127.0.0.1/
curl -s -o /dev/null -w 'admin=%{http_code}\n' -H 'Host: admin.mourn.top' http://127.0.0.1/

echo '=== 8. 清理上一版代码 ==='
rm -rf /opt/blog/user.prev /opt/blog/admin.prev
echo '完成。数据目录保持不变。'
