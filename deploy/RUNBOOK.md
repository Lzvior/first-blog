# 运维手册（服务器部署）

适用：`39.107.30.128`，前台 `mourn.top`，后台 `admin.mourn.top`。

## 组件

| 组件 | 位置 | 说明 |
| --- | --- | --- |
| 前台代码 | `/opt/blog/user` | Astro 静态构建 |
| 后台代码 | `/opt/blog/admin` | Node 服务 + 内容 API |
| 上线版本 | `/opt/blog/current` | 符号链接，指向 `releases/<version>` |
| 版本历史 | `/var/lib/blog-data/releases/` | 保留最近 3 个 |
| 内容数据 | `/var/lib/blog-data/{src,public}` | 文章、JSON、上传 |
| 配置 | `/etc/blog-admin.env` | 凭据与部署参数 |

### 安全与低内存配置参考（`/etc/blog-admin.env`）

在服务器上执行以下命令生成强哈希与独立会话密钥（切勿写入仓库）：

```bash
cd /opt/blog/admin
node -e "import('./api/_lib/writing-session.mjs').then(m => console.log('WRITING_PASSWORD_HASH=' + m.hashPassword(process.argv[1])))" '你的新密码'
echo "WRITING_SESSION_SECRET=$(openssl rand -hex 32)"
echo "TRUST_PROXY_HEADERS=1"
```

若要收紧 `blog-admin.service` 的 Node 常驻堆内存，可在 systemd `[Service]` 下设置 `NODE_OPTIONS=--max-old-space-size=128`，**同时确保 `SITE_BUILD_COMMAND` 前缀带 `NODE_OPTIONS=""` 或显式更大上限**，以免 Astro 构建子进程继承 128 MB 触发 OOM。

nginx 侧建议为 `admin.mourn.top` 配置代理头与状态端点限制：

```nginx
proxy_set_header Host $host;
proxy_set_header X-Real-IP $remote_addr;
proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
proxy_set_header X-Forwarded-Proto $scheme;
proxy_set_header X-Forwarded-Host $host;

# 可选：进一步在 nginx 层屏蔽公网访问 /api/build/status
location = /api/build/status {
    allow 127.0.0.1;
    deny all;
    proxy_pass http://127.0.0.1:8788;
}
```

## 日常操作

### 改内容（推荐）

后台 `https://admin.mourn.top/` 根路径保存 → 15 秒防抖 → 自动构建（约 60 秒）→ 原子切换。

观察进度：

```bash
curl -s http://127.0.0.1:8788/api/build/status
# state: queued(防抖中) / building(构建中) / idle(空闲)
# version: 版本变化才算发布完成；lastError 非空表示失败
```

判断"是否已发布"要看 `version` 变化，不能只看 `state`。

### 手动触发重建

```bash
curl -X POST -H "Cookie: writing_session=<会话>" http://127.0.0.1:8788/api/build/rebuild
```

### 回滚

```bash
ls -1 /var/lib/blog-data/releases
ln -sfn /var/lib/blog-data/releases/<目标版本> /opt/blog/current
```

切换立即生效（nginx 直接跟随链接），不需要重启。

### 升级代码

```bash
bash deploy/server-deploy.sh /tmp/blog-src.tar.gz
```

脚本会保留 `/var/lib/blog-data`，失败时上一版代码仍在 `user.prev`/`admin.prev`。

### 备份数据

```bash
tar -czf /root/blog-data-$(date +%F).tar.gz -C /var/lib/blog-data src public
```

只备份 `src` 与 `public` 即可；`releases` 可由内容重建。

### 恢复数据

```bash
systemctl stop blog-admin
tar -xzf /root/blog-data-<日期>.tar.gz -C /var/lib/blog-data
systemctl start blog-admin
curl -X POST -H "Cookie: writing_session=<会话>" http://127.0.0.1:8788/api/build/rebuild
```

## 排障

| 现象 | 检查 |
| --- | --- |
| 前台 403/404 但文件存在 | 目录权限：`releases` 与 `public/uploads` 需 `755`，文件 `644`（服务 `UMask=0022`） |
| 保存后一直不变 | `curl /api/build/status` 看 `lastError`；`journalctl -u blog-admin -n 50` |
| 构建报 `EACCES .config/astro` | 服务需要可写 `HOME=/var/lib/blog-admin` |
| `/uploads/` 404 | nginx 用 `alias` 且不得配 `try_files`；目录需 `o+rx` |
| 登录后立刻退出 | HTTP 访问时 Cookie 不带 `Secure`，HTTPS 才带；混用协议会丢会话 |

## 日志

- 服务：`journalctl -u blog-admin -f`
- nginx：`tail -f /var/log/nginx/{access,error}.log`
- 构建输出随服务日志输出（`pnpm build` 的 stdout/stderr）
