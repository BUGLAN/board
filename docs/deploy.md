# 部署 Board 服务端

当前生产服务：

```text
root@192.6.121.199:/root/server/board
current -> releases/vX.Y.Z
systemd: board-server.service
监听: 127.0.0.1:7420
```

`https://board.buglan.com` 由 Cloudflare 回源到生产机的 HAProxy，HAProxy 按 SNI 转给本机 Caddy，Caddy 再反代到 `127.0.0.1:7420`。响应头里的 `x-board-origin: new` 表示请求走到的是这台生产机。

```
浏览器 / 桌面端 ─┐
board CLI ───────┼─ HTTPS ─▶ Cloudflare ─▶ HAProxy:443 ─▶ Caddy:8443 ─▶ board-server:7420
                 ┘
```

GitHub Actions 只跑测试、构建 Release 产物，不部署服务端。服务端由发版卡在构建机上执行 `npm run release`，再用部署目录里的 `deploy.sh` 发布。

## 生产布局

```text
/root/server/board/
  .env                          GitHub 登录配置和服务端环境变量
  current -> releases/vX.Y.Z    正在运行的版本，原子切换
  releases/
    vX.Y.Z/board-server         每个 tag 一份二进制
  data/
    board.db                    SQLite 数据库
    files/                      卡片附件（按内容命名，写入后不变）
    backups/                    每日备份；附件在 backups/files/
  logs/
  run-board-server.sh           systemd 的入口，读取 .env 后启动 current/board-server
  deploy/
    backup.sh                   每日备份
    verify-server.sh            部署后验收
```

数据目录和进程都属于 `board:board`；`current`、`releases/` 和 unit 文件由 root 管理。

## 首次准备

生产机需要 `board` 用户、目录和 systemd 服务。以下命令在 `root@192.6.121.199` 上执行。

```sh
useradd --system --home /root/server/board --shell /usr/sbin/nologin board
install -d -o board -g board /root/server/board/data /root/server/board/logs
install -d -o board -g board /root/server/board/data/files /root/server/board/data/backups
install -d -m 755 /root/server/board/releases
install -m 755 deploy/run-board-server.sh /root/server/board/run-board-server.sh
install -d /root/server/board/deploy
install -m 755 deploy/backup.sh deploy/verify-server.sh /root/server/board/deploy/
```

`.env` 权限设为 600，填写 GitHub OAuth App 和允许登录的账号：

```dotenv
BOARD_PUBLIC_URL=https://board.buglan.com
BOARD_GITHUB_CLIENT_ID=...
BOARD_GITHUB_CLIENT_SECRET=...
BOARD_GITHUB_USER=...
BOARD_HOST=127.0.0.1
BOARD_PORT=7420
BOARD_MAX_FILE_MB=100
TZ=Asia/Shanghai
RUST_LOG=info
```

`board-server` 线上只接受 GitHub 登录模式：缺少 `BOARD_PUBLIC_URL`、`BOARD_GITHUB_CLIENT_ID`、`BOARD_GITHUB_CLIENT_SECRET` 或 `BOARD_GITHUB_USER` 时拒绝启动。`--local` 只用于本机，不能和 `BOARD_PUBLIC_URL` 一起使用。

单个附件的大小上限在界面的「设置 → 附件」里改，保存后马上生效，界面和 `board` 命令行都按它检查。`BOARD_MAX_FILE_MB`（MB，10–10240 的整数，不设是 100，写错时拒绝启动）只在没在界面上改过时起作用：改过之后以界面为准，再改它没有效果。上传、下载都边收边写、边读边发，内存占用不随文件大小增长；调大时留够磁盘。前面的反向代理限制了请求体大小时（nginx 默认 1 MB，`client_max_body_size`），要调到比它大 1 MB 以上。

`/etc/systemd/system/board-server.service`：

```ini
[Unit]
Description=Board server
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=board
Group=board
WorkingDirectory=/root/server/board
ExecStart=/root/server/board/run-board-server.sh
Restart=on-failure
RestartSec=3
LimitNOFILE=65536
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=full
ReadWritePaths=/root/server/board/data /root/server/board/logs

[Install]
WantedBy=multi-user.target
```

```sh
systemctl daemon-reload
systemctl enable --now board-server.service
```

反向代理只监听本机：HAProxy 的 `board.buglan.com` 走 Caddy `127.0.0.1:8443`，Caddy 再反代 `127.0.0.1:7420`。SSE 必须关闭缓冲（Caddy 里是 `flush_interval -1`）；不要把 `7420` 直接暴露到公网。

## 构建和部署

在 Mac Mini（Board 机器名 `mini`）上执行：

```sh
~/server/board-deploy/deploy.sh 0.1.66
```

脚本会：

1. 在 `~/server/board-build/v<版本>` 检出 tag；
2. `npm ci`、`npm run build:web`；
3. `cargo zigbuild --release --locked --target x86_64-unknown-linux-musl -p board-server`；
4. 上传到 `/root/server/board/releases/v<版本>/board-server`；
5. 原子切换 `current`，重启 `board-server.service`；
6. 用新二进制的 `healthcheck` 核对 `github` 模式、版本和提交；失败时切回上一版本并重启。

界面没改时可加 `--skip-web`，但 `web/dist/index.html` 必须已经存在。构建需要 `zig`、`cargo-zigbuild`，并装好 `x86_64-unknown-linux-musl` target。

手工构建时用仓库里的脚本，产物在 `deploy/bin/board-server`：

```sh
./deploy/build-linux.sh
./deploy/build-linux.sh --skip-web
```

部署后也可以在生产机手动验收：

```sh
cd /root/server/board
./deploy/verify-server.sh 0.1.66 9d8353f
```

## 发版

发版由人决定，版本号规则见 [AGENTS.md](../AGENTS.md)「发版」：x 只由人决定；y 是重构或大升级；z 是修复和比较小的新功能。第一个 tag 是 `v0.1.0`。

1. 在构建机的开发仓库里同步到最新 `main`，跑完整检查：

   ```sh
   git fetch origin
   git merge --ff-only origin/main
   unset BOARD_URL BOARD_TOKEN
   npm test
   ```

2. 预览这一版提交，再发版：

   ```sh
   npm run release -- 0.1.66 --dry-run
   npm run release -- 0.1.66 --push
   ```

   `scripts/release.mjs` 会改版本号文件、生成 `CHANGELOG.md`、提交 `chore: 发版 vX.Y.Z`、打注释 tag、推 `main` 和 tag，然后等这一版的 `board-sha256.txt` 可下载（最多 60 分钟）。推 tag 只触发 GitHub Release 构建，不部署服务端。

3. 用同一个版本部署服务端：

   ```sh
   ~/server/board-deploy/deploy.sh 0.1.66
   ```

4. 验收：

   ```sh
   curl -fsS https://board.buglan.com/api/health
   ssh -o BatchMode=yes root@192.6.121.199 'systemctl is-active board-server; readlink /root/server/board/current'
   ```

   `version`、`commit` 要和 tag 一致，`ok`、`ui` 必须为 `true`，`current` 必须指向 `releases/v<版本>`。

Board 上的发版卡只写一处「Board 机器」；开工前核对 `BOARD_HOST`，不一致就交给人。发版卡按 `.agents/skills/board-skills/release.md` 推送、打 tag、同步里程碑和交审。

tag 推出去后不改、不删、不挪；发错了就再发一个版本。

## CI：测试与 Release

`.github/workflows/deploy.yml`：

| 触发 | 做什么 |
|---|---|
| 推 `main` | `npm ci`、`cargo test`、界面类型检查和单元测试；不部署 |
| 推 `v*` tag | 核对 tag、`Cargo.toml` 和 `CHANGELOG.md`；跑测试；构建 skill、桌面端安装包、更新清单和 GitHub Release |

CI 不持有服务器 SSH 凭据，也不执行部署。服务端发布只有一个入口：构建机上的 `deploy.sh`。

## 备份与恢复

生产机每天 04:00 由 `board-backup.timer` 执行 `deploy/backup.sh`，备份到 `data/backups/`，保留 14 天。`board-server backup` 是 SQLite 在线备份，服务运行时也能得到一致的快照；附件补到 `data/backups/files/`。

`/etc/systemd/system/board-backup.service`：

```ini
[Unit]
Description=Board database backup
After=board-server.service

[Service]
Type=oneshot
User=board
Group=board
WorkingDirectory=/root/server/board
ExecStart=/root/server/board/deploy/backup.sh
```

`/etc/systemd/system/board-backup.timer`：

```ini
[Unit]
Description=Daily Board database backup

[Timer]
OnCalendar=*-*-* 04:00:00
Persistent=true
RandomizedDelaySec=5m

[Install]
WantedBy=timers.target
```

```sh
systemctl daemon-reload
systemctl enable --now board-backup.timer
systemctl start board-backup.service
systemctl list-timers board-backup.timer
```

失败时看 `journalctl -u board-backup.service`。脚本任何一步失败都会返回非零，并在最后一行打印「失败」。

本机拉取用 `~/server/board-deploy/backup-pull.sh`，默认从 `root@192.6.121.199:/root/server/board/data/backups` 拉到 `~/server/board-backups/current/`。LaunchAgent 是 `~/Library/LaunchAgents/com.buglan.board-backup-pull.plist`，每天 04:30 运行，日志在 `~/server/board-backups/current/`。

### 恢复数据库

```sh
systemctl stop board-server
cd /root/server/board
cp data/backups/board-YYYYMMDD-HHMMSS.db data/board.db
rm -f data/board.db-wal data/board.db-shm
chown board:board data/board.db
systemctl start board-server
```

附件补回 `data/files/`（已有的不覆盖）：

```sh
mkdir -p data/files
cp -n data/backups/files/* data/files/
chown -R board:board data/files
```

恢复演练：把最新备份和 `backups/files/` 拷到临时目录，在临时目录用当前二进制跑 `./current/board-server --local --db /tmp/board-restore/board.db --port 7421`，核对卡片数量和附件，完成后停掉临时服务。

### 回滚

`releases/` 里保留着旧版本。切回指定版本：

```sh
cd /root/server/board
ln -sfn releases/vX.Y.Z current.next
mv -Tf current.next current
systemctl restart board-server
curl -fsS http://127.0.0.1:7420/api/health
```

需要回到某个 tag 时，在构建机上重新执行 `~/server/board-deploy/deploy.sh <版本号>`；脚本会把二进制放进 `releases/v<版本号>` 并重新切换。

## 日志和排查

- 服务状态：`systemctl status board-server`
- 实时日志：`journalctl -u board-server -f`
- 最近日志：`journalctl -u board-server -n 200 --no-pager`
- 线上版本：`curl -s https://board.buglan.com/api/health`
- 当前二进制：`readlink /root/server/board/current`
- 本机验收：`/root/server/board/current/board-server healthcheck --url http://127.0.0.1:7420 --expect-mode github`

每个请求一行：方法、路径（不含查询参数）、状态码、耗时、是谁（GitHub 账号，或 `claude/opus-5.5（令牌#3）`）。令牌和 Cookie 不写进日志。成功的心跳（`/api/agents/beat`、`/api/hosts/<机器>/beat`）和日志上传默认只记 DEBUG，排查时用 `RUST_LOG=debug` 打开，排查完改回 `info` 并重启。

## 自己部署的桌面端

桌面端（`src-tauri/`）里没有写死的服务端地址。装官方安装包的电脑第一次打开时，按下面的顺序决定连哪个服务端：

| 顺序 | 在哪 | 说明 |
|---|---|---|
| 1 | 环境变量 `BOARD_URL` | 开发时用；从图标启动时一般看不到 shell 里的变量 |
| 2 | `~/.board/config.toml` 的 `url` | 和 `board login` 写的是同一项 |
| 3 | 构建时注入的 `BOARD_DEFAULT_URL` | 官方安装包在发版工作流里用 GitHub 变量 `DEPLOY_URL` 注入 |
| — | 都没有 | 显示「连接服务端」页，填地址并校验 `/api/health` |

自己部署时，装官方安装包后在「连接服务端」页填自己的地址，或者构建前设：

```sh
BOARD_DEFAULT_URL=https://board.example.com npm run desktop:build
```

「连接服务端」页和设置 → 账号的「切换服务端」都会先校验 `/api/health`，不是 Board 服务端时当场报错，不写配置。本机命令只对当前服务端地址的页面开放，换地址后会按新地址重新放行。

## 桌面端安装包与更新

Release 里的桌面端附件都从 tag 构建：

| 文件 | 平台 |
|---|---|
| `Board_<版本>_universal.dmg` | macOS（Apple Silicon + Intel） |
| `Board_<版本>_x64-setup.exe` | Windows x64 NSIS 安装包 |
| `Board_<版本>_x64_en-US.msi` | Windows x64 MSI |
| `Board_<版本>_x64_portable.zip` | Windows x64 便携版 |
| `board-skills.zip` | 各平台 `board` 的 skill |
| `latest.json` | 桌面端「检查更新」的清单 |

桌面端读 `https://github.com/buglan/board/releases/latest/download/latest.json`，清单里的签名由 `src-tauri/tauri.conf.json` 的 `plugins.updater.pubkey` 校验。私钥只放在 GitHub secret `TAURI_SIGNING_PRIVATE_KEY`，仓库里没有；私钥丢失只能换一对新密钥再发一版。

发版后确认 Release 里有 `latest.json` 和两个平台的更新包；装上一版桌面端，在设置 → 桌面端更新里应能检查到新版本。

## 本机模式

不部署、只在自己电脑上用时：

```sh
cargo run -p board-server -- --local --db .dev/dev.db
```

只监听 `127.0.0.1:7420`，不需要登录，数据在 `--db` 指定的文件。浏览器打开 `http://127.0.0.1:7420`，在「Agent → 访问令牌」新建令牌后：

```sh
board login --url http://127.0.0.1:7420 --token <访问令牌>
```
