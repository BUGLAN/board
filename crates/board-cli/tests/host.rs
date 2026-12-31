//! `board host` / `board dispatch` 端到端（任务下发需求 §十二）：起一个服务端，在后台跑真的 board host，
//! 「agent」是一个 shell 脚本（按 mode 文件决定交审、崩溃还是一直睡），用配置文件的 `[agents.claude]` 换掉内置模板。
//! board host 经 `board acp` 用 ACP 驱动它：脚本先答 initialize、session/new，从 session/prompt 里取出提示词，
//! 之后照旧按提示词做事；说的话直接打到标准输出（不是协议帧，日志里原样记成文字）。
#![cfg(unix)]

mod common;
use common::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const FAKE: &str = r#"#!/bin/sh
# 假 agent：讲 ACP（board acp 启动它，不带参数）；按 $FAKE_DIR/mode 决定做什么
if [ "$1" = "--version" ]; then echo "9.9.9 (fake)"; exit 0; fi
# claude mcp add-json --scope user <名称> <JSON> / claude mcp remove --scope user <名称>：改 ~/.claude.json 的 mcpServers
if [ "$1" = "mcp" ]; then
  python3 -c '
import json, os, sys
p = os.path.expanduser("~/.claude.json")
d = json.load(open(p)) if os.path.exists(p) else {}
a = sys.argv[1:]
d.setdefault("mcpServers", {})
if a[1] == "add-json":
    d["mcpServers"][a[4]] = json.loads(a[5])
elif a[1] == "remove":
    d["mcpServers"].pop(a[4], None)
json.dump(d, open(p, "w"))
' "$@"
  exit $?
fi
# ACP 握手：答 initialize、session/new；session/prompt 里的提示词当成 $1，下面照旧按它做事
read -r l
# 身份（#667）：有 $FAKE_DIR/auth 时像 codex-acp 那样公布 _meta.authStatus，握手后马上推 _auth/status_update
if [ -f "$FAKE_DIR/auth" ]; then
  echo '{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1,"agentInfo":{"name":"fake-agent","version":"9.9.9"},"agentCapabilities":{"_meta":{"authStatus":{}}}}}'
  echo "{\"jsonrpc\":\"2.0\",\"method\":\"_auth/status_update\",\"params\":{\"authStatus\":$(cat "$FAKE_DIR/auth")}}"
else
  echo '{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1,"agentInfo":{"name":"fake-agent","version":"9.9.9"}}}'
fi
# 按角色换供应商：先答 providers/set（把收到的地址记下来），再答 session/new。只问身份的（--auth only）、
# 不是订阅的（--auth subscription）不开会话，标准输入结束就退出
read -r l || exit 0
case "$l" in *'"providers/set"'*)
  printf '%s\n' "$l" | sed 's/.*"baseUrl":"\([^"]*\)".*/\1/' > "$FAKE_DIR/provider-url"
  echo '{"jsonrpc":"2.0","id":1,"result":{}}'
  read -r l; echo '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s1"}}' ;;
*) echo '{"jsonrpc":"2.0","id":1,"result":{"sessionId":"s1"}}' ;;
esac
read -r l
pid=$(printf '%s\n' "$l" | sed 's/.*"id":\([0-9]*\).*/\1/')
set -- "$(printf '%s\n' "$l" | sed 's/.*"text":"\([^"]*\)".*/\1/')"
# 这一轮正常结束：回 prompt 的响应（board acp 拿到 end_turn 以 0 退出）
end() { echo "{\"jsonrpc\":\"2.0\",\"id\":$pid,\"result\":{\"stopReason\":\"end_turn\"}}"; exit 0; }
upd() { echo "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"s1\",\"update\":$1}}"; }
# 查额度（board acp --usage /usage）：像 Claude Code 那样本地答额度的文字，不跑 agent
# （文字里的换行是 JSON 的 \n：用 printf '%s\n' 原样打，sh 的 echo 会把它变成真换行）
case "$1" in /usage)
  printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Current session: 43% used · resets 10:59pm (Europe/Berlin)\nCurrent week (all models): 58% used · resets Nov 27 at 5:59pm (Europe/Berlin)"}}}}'
  end ;;
esac
# 自检问的那一句：答出 skill 的名字；mode 是 nologin 时像没登录的 Claude Code 那样报错退出
case "$1" in *不要执行任何命令*)
  if [ "$(cat "$FAKE_DIR/mode" 2>/dev/null)" = "nologin" ]; then echo "Not logged in · Please run /login"; exit 1; fi
  # pair：等另一个自检也开始了才回答（最多 20 秒），测几个 agent 的自检同时做
  if [ "$(cat "$FAKE_DIR/mode" 2>/dev/null)" = "pair" ]; then
    : > "$FAKE_DIR/selftest.$$"
    n=0; while [ "$(ls "$FAKE_DIR" | grep -c '^selftest\.')" -lt 2 ] && [ $n -lt 200 ]; do sleep 0.1; n=$((n+1)); done
  fi
  # 像真的 agent 那样边想边说：名字被拆进几帧，中间夹着 usage_update（#582）
  upd '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"board"}}'
  upd '{"sessionUpdate":"usage_update","used":1,"size":2}'
  upd '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"-skills"}}'
  end ;;
esac
# 一行都不输出（Claude Code -p 运行中就是这样）：不该按「没输出多久算卡住」停止。放在前面，下面几行也不打
if [ "$(cat "$FAKE_DIR/mode")" = "quiet" ]; then
  echo $$ > "$FAKE_DIR/agent.pid"
  exec sleep 120
fi
echo "prompt: $1"
echo "as: $BOARD_AS host: $BOARD_HOST board: $BOARD"
# 共用环境变量：这个项目生效的值，值的那一份（BOARD_ENV_*）不该留在 agent 的环境里
echo "shared: ${SHARED_ORG:-none} ${SHARED_TOKEN:-none} ${BOARD_ENV_SHARED_ORG:-gone} ${BOARD_ENVS:-gone}"
# 在当前目录（board host 备好的 worktree）里留一个没提交的文件：测半成品交接
[ -f "$FAKE_DIR/leave" ] && cp "$FAKE_DIR/leave" ./half.txt
[ -f "$BOARD_CONFIG" ] && echo "config: ok"
[ -x "$BOARD_EXE" ] && echo "exe: ok"
id=$(echo "$1" | sed 's/.*#\([0-9]*\)任务.*/\1/')
# 拆解「未整理」里的条目：提示词是「/board-skills 拆解 …#<ID>需求（…）」
need=$(echo "$1" | sed -n 's/^\/board-skills 拆解 .*#\([0-9]*\)需求.*/\1/p')
case "$(cat "$FAKE_DIR/mode")" in
  split2)
    # 按提示词拆出两张，记回未整理、挂在原需求下面，在原条目上评论后退出 0
    env -u BOARD_TOKEN "$BOARD_BIN" new "拆出的一" --inbox --from "$need" >/dev/null || exit 9
    env -u BOARD_TOKEN "$BOARD_BIN" new "拆出的二" --inbox --from "$need" >/dev/null || exit 9
    env -u BOARD_TOKEN "$BOARD_BIN" comment "$need" "拆成了两张" >/dev/null
    echo "拆完了 #$need"
    end ;;
  split0)
    echo "没拆出来 #$need"
    end ;;
  joiner)
    # 加入协作：在卡片上说一句，等测试放行（$FAKE_DIR/go）再正常结束
    card=$(echo "$1" | sed -n 's/^\/board-skills 加入 .*#\([0-9]*\)协作.*/\1/p')
    env -u BOARD_TOKEN "$BOARD_BIN" comment "$card" "$BOARD_AS 到了" >/dev/null || exit 9
    n=0; while [ ! -f "$FAKE_DIR/go" ] && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); done
    echo "参与完了"
    end ;;
  chat)
    # 机器对话：第一轮答完、留在同一个会话里等第二轮；第二轮收到后直接退出，让 board host 回报 exit
    upd '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"第一轮回答"}}'
    echo "{\"jsonrpc\":\"2.0\",\"id\":$pid,\"result\":{\"stopReason\":\"end_turn\"}}"
    read -r l
    echo "chat exit: $l" >&2
    exit 0 ;;
  chatwait)
    # 机器对话里自己占名字、在 board wait 里等留言（没有输出）等到超时；再等一次，测试放行（$FAKE_DIR/go）后被 kill -9，
    # 从此再也不动。对话不带连接，用测试写的 $FAKE_DIR/conn
    . "$FAKE_DIR/conn"
    "$BOARD_BIN" check >/dev/null || exit 9
    "$BOARD_BIN" wait 1 --timeout 6 --json > "$FAKE_DIR/waited.tmp"
    mv "$FAKE_DIR/waited.tmp" "$FAKE_DIR/waited"
    "$BOARD_BIN" wait 1 --timeout 3600 > /dev/null 2>&1 &
    w=$!
    n=0; while [ ! -f "$FAKE_DIR/go" ] && [ $n -lt 600 ]; do sleep 0.1; n=$((n+1)); done
    kill -9 $w
    exec sleep 120 ;;
  review)
    # 像 dsh 那样拿不到名字像密钥的环境变量：令牌只能从 BOARD_CONFIG 指向的文件里读
    env -u BOARD_TOKEN "$BOARD_BIN" beat "$id" --final >/dev/null && env -u BOARD_TOKEN "$BOARD_BIN" move "$id" review >/dev/null
    echo "交审了"
    end ;;
  nudge)
    # 卡片 #454：第一轮没交审就结束这一轮（像 Claude Code 把长命令放到后台、结束这一轮等通知）；board acp 查到卡片还在
    # 这个名字手里，在同一个会话里续一轮：读下一条 prompt，这一轮交审
    echo "{\"jsonrpc\":\"2.0\",\"id\":$pid,\"result\":{\"stopReason\":\"end_turn\"}}"
    read -r l
    pid=$(printf '%s\n' "$l" | sed 's/.*"id":\([0-9]*\).*/\1/')
    echo "续轮：$(printf '%s\n' "$l" | sed 's/.*"text":"\([^"]*\)".*/\1/')"
    env -u BOARD_TOKEN "$BOARD_BIN" beat "$id" --final >/dev/null && env -u BOARD_TOKEN "$BOARD_BIN" move "$id" review >/dev/null
    echo "交审了"
    end ;;
  session)
    # 定时领取的会话：交审后 board next 接着做，直到 SESSION_DONE
    while :; do
      env -u BOARD_TOKEN "$BOARD_BIN" beat "$id" --final >/dev/null && env -u BOARD_TOKEN "$BOARD_BIN" move "$id" review >/dev/null
      echo "交审了 #$id"
      out=$(env -u BOARD_TOKEN "$BOARD_BIN" next --json) || { echo "会话结束"; end; }
      id=$(echo "$out" | sed -n 's/^  "id": \([0-9]*\),*$/\1/p' | head -1)
      # 真的 agent 做一张要几分钟；这里等一下，让 board host 先换到新的派发再写下一张的输出
      sleep 1
    done ;;
  crash)
    echo "working"
    echo "boom"
    exit 3 ;;
  crashgo)
    # 起来了（上面已经留好文件）先说一声，等测试放行（$FAKE_DIR/go）再异常退出：只量收尾那一段，不把开始派发时的准备算进去
    : > "$FAKE_DIR/ready"
    n=0; while [ ! -f "$FAKE_DIR/go" ] && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); done
    echo "boom"
    exit 3 ;;
  rate)
    # 跑卡时像 Claude Code 那样推额度（5 小时、本周两个窗口），等测试放行（$FAKE_DIR/go）再交审：board host 在派发期间就要报上去
    upd '{"sessionUpdate":"usage_update","used":1,"size":2,"_meta":{"_claude/rateLimit":{"status":"allowed","rateLimitType":"five_hour","resetsAt":1795676400,"unifiedWindows":{"five_hour":{"status":"allowed","resetsAt":1795676400,"utilization":0.39},"seven_day":{"status":"allowed","resetsAt":1795831200,"utilization":0.57}}}}}'
    n=0; while [ ! -f "$FAKE_DIR/go" ] && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); done
    env -u BOARD_TOKEN "$BOARD_BIN" beat "$id" --final >/dev/null && env -u BOARD_TOKEN "$BOARD_BIN" move "$id" review >/dev/null
    echo "交审了"
    end ;;
  quota)
    # 卡片 #668：像 Codex 那样额度用完，session/prompt 回错（data 里 codex_error_info）
    echo "{\"jsonrpc\":\"2.0\",\"id\":$pid,\"error\":{\"code\":-32603,\"message\":\"Internal error\",\"data\":{\"message\":\"You've hit your usage limit. Try again later.\",\"codex_error_info\":\"usage_limit_exceeded\"}}}"
    read -r l
    exit 0 ;;
  leak)
    # 像 agent 执行 env、报错时带出请求头那样，把令牌和其他密钥打到标准输出/标准错误
    echo "BOARD_TOKEN=$BOARD_TOKEN"
    echo "Authorization: Bearer $BOARD_TOKEN"
    echo "key ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" >&2
    echo "working"
    exit 3 ;;
  orphan)
    # 留下一个忽略 SIGTERM 的子进程（同一进程组），自己先退出
    ( trap '' TERM; exec sleep 60 ) &
    echo $! > "$FAKE_DIR/child.pid"
    echo "left a child"
    exit 0 ;;
  grandchild)
    # 先留下一个忽略 SIGTERM 的子进程（同一进程组），自己接着睡：board host 退出时两个都要结束（卡片 #251）。
    # 子进程忽略 SIGTERM，只有 `kill_rest()` 的 SIGKILL 能结束它
    ( trap '' TERM; exec sleep 60 ) &
    echo $! > "$FAKE_DIR/child.pid"
    echo "started a child"
    echo $$ > "$FAKE_DIR/agent.pid"
    exec sleep 60 ;;
  stream)
    # ACP 的 session/update：先说一句话、调一个工具，等测试写 go 文件再出结果；这一轮因为输出长度到了上限结束（退出码 3）
    upd '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"先领卡，"}}'
    upd '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"再跑测试。"}}'
    upd '{"sessionUpdate":"tool_call","toolCallId":"t1","kind":"execute","title":"cargo test","status":"pending","rawInput":{"command":"cargo test"}}'
    touch "$FAKE_DIR/streamed"
    i=0; while [ ! -f "$FAKE_DIR/go" ] && [ $i -lt 300 ]; do sleep 0.1; i=$((i+1)); done
    upd '{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"failed","rawOutput":{"output":"test failed","exit_code":101}}'
    upd '{"sessionUpdate":"usage_update","used":5000,"size":200000,"cost":{"amount":0.5,"currency":"USD"}}'
    echo "{\"jsonrpc\":\"2.0\",\"id\":$pid,\"result\":{\"stopReason\":\"max_tokens\",\"usage\":{\"inputTokens\":100,\"outputTokens\":10}}}"
    read -r l; exit 0 ;;
  chatty)
    # 输出一行就再也不输出：到「没输出多久算卡住」的时间该被停止
    echo "working"
    echo $$ > "$FAKE_DIR/agent.pid"
    exec sleep 120 ;;
  wait)
    # 在 board wait 里等留言（没有输出）等到超时；再等一次，测试放行（$FAKE_DIR/go）后被 kill -9，从此再也不动。
    # 几个会话同时跑（一张卡一个），文件名都带卡片的 ID
    card=$(echo "$1" | sed 's/^[^#]*#\([0-9]*\).*/\1/')
    env -u BOARD_TOKEN "$BOARD_BIN" wait "$card" --timeout 6 --json > "$FAKE_DIR/waited.tmp$card"
    mv "$FAKE_DIR/waited.tmp$card" "$FAKE_DIR/waited.$card"
    env -u BOARD_TOKEN "$BOARD_BIN" wait "$card" --timeout 3600 > /dev/null 2>&1 &
    w=$!
    n=0; while [ ! -f "$FAKE_DIR/go" ] && [ $n -lt 600 ]; do sleep 0.1; n=$((n+1)); done
    kill -9 $w
    echo $$ > "$FAKE_DIR/agent.pid$card"
    exec sleep 120 ;;
  stubborn)
    # board host 退出时不要马上结束：让旧 host 和新 host 的启动撞在一起
    trap '' TERM
    echo "stubborn"
    echo $$ > "$FAKE_DIR/agent.pid"
    exec sleep 120 ;;
  parent)
    # board host 被 kill -9 后，board acp 读到标准输入 EOF，发 session/cancel
    echo "waiting for parent"
    echo $$ > "$FAKE_DIR/agent.pid"
    touch "$FAKE_DIR/prompted"
    while read -r l; do
      case "$l" in
        *'"session/cancel"'*)
          echo "got: $l" >&2
          : > "$FAKE_DIR/cancelled"
          echo '{"jsonrpc":"2.0","id":2,"result":{"stopReason":"cancelled"}}'
          read -r l
          exit 0 ;;
      esac
    done
    exit 130 ;;
  *)
    echo "sleeping"
    echo $$ > "$FAKE_DIR/agent.pid"
    exec sleep 60 ;;
esac
"#;

struct Rig {
    s: Server,
    fake: PathBuf,
    repo: PathBuf,
    _tmp: tempfile::TempDir,
}

impl Rig {
    fn new() -> Rig {
        let s = start();
        let tmp = tempfile::tempdir().unwrap();
        let fake = tmp.path().join("fake-agent.sh");
        std::fs::write(&fake, FAKE).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let conf = s.home.join(".board");
        std::fs::create_dir_all(&conf).unwrap();
        std::fs::write(
            conf.join("config.toml"),
            format!(
                // 机器上真装了 dsh、codex 也不用它们：都换成找不到的命令（默认 agent 就是 claude）。
                // 不换的话启动时会真的执行它们的 --version（codex 要一两秒，机器忙时更久），同名第二个 host 来不及在时限内退出
                "[agents.dsh]\ncmd = [\"board-test-no-such-command\"]\n\n[agents.claude]\ncmd = [\"{}\"]\n\n[agents.codex]\ncmd = [\"board-test-no-such-command\"]\n",
                fake.display()
            ),
        )
        .unwrap();
        // Claude Code 自己的配置文件里的模型：board host 读出来上报，派发名字的第二段用它（mbp/opus-5.5）
        let claude = s.home.join(".claude");
        std::fs::create_dir_all(&claude).unwrap();
        std::fs::write(claude.join("settings.json"), "{\"model\": \"opus-5.5\"}\n").unwrap();
        let rig = Rig { s, fake, repo, _tmp: tmp };
        // board host 用的令牌是「添加机器」给 mbp 建的机器令牌：只有它能登记新机器（#507）
        rig.bind("mbp");
        rig
    }

    /// 把 board host 用的令牌绑定到机器名 `name`（像「添加机器」给这台机器新建的机器令牌）
    fn bind(&self, name: &str) {
        let store = board_core::Store::open(&self.s.db).unwrap();
        store.conn().execute("UPDATE auth_tokens SET host = ?1", [name]).unwrap();
    }

    fn mode(&self, m: &str) {
        std::fs::write(self.fake.parent().unwrap().join("mode"), m).unwrap();
    }

    /// board host 启动时读的 `BOARD_HOST_MINUTE_MS`：兜底相关的测试先写 `minute-ms` 文件把它缩短，
    /// 其余按默认的 60 秒
    fn minute_ms(&self) -> String {
        std::fs::read_to_string(self.fake.parent().unwrap().join("minute-ms"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "60000".into())
    }

    /// 这台机器的工作空间：`<临时目录>/ws`，`default` 项目（`default/main` 在里面）的目录就是 `<工作空间>/default`
    fn ws(&self) -> PathBuf {
        self.repo.with_file_name("ws")
    }

    /// 像桌面端那样配好工作空间：`default` 项目的目录摆到 `<工作空间>/default`（`repo` 作为它的内容）
    fn ws_ready(&self) -> PathBuf {
        let dir = self.ws().join("default");
        if !dir.exists() {
            std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
            std::fs::rename(&self.repo, &dir).unwrap();
        }
        dir
    }

    fn host(&self, name: &str) -> HostChild {
        self.ws_ready();
        let ws = format!("--workspace={}", self.ws().display());
        self.host_with(&["host", "--name", name, &ws])
    }

    /// 同名 host 明确还活着时，第二个不要等默认的 60 秒：测试里缩短到 0.5 秒
    fn host_gives_up(&self, name: &str) -> HostChild {
        self.ws_ready();
        let ws = format!("--workspace={}", self.ws().display());
        self.spawn_host_env(&["host", "--name", name, &ws], false, &[("BOARD_HOST_RESTART_WAIT_MS", "500")])
    }

    fn host_with(&self, args: &[&str]) -> HostChild {
        self.spawn_host(args, false)
    }

    /// `board host --service …`（守护进程）：board host 异常退出后重启的等待缩短到 0.5 秒
    fn service(&self, name: &str) -> HostChild {
        self.ws_ready();
        let ws = format!("--workspace={}", self.ws().display());
        self.spawn_host_env(
            &["host", "--service", "--name", name, &ws],
            false,
            &[("BOARD_HOST_RESTART_MS", "500"), ("BOARD_HOST_RESTART_WAIT_MS", "500")],
        )
    }

    /// 像桌面端那样运行：`BOARD_HOST_STDIN=1`，标准输入接管道（写一行 reload 通知重新读配置，关掉就退出）
    fn host_desktop(&self) -> HostChild {
        self.spawn_host(&["host"], true)
    }

    fn spawn_host(&self, args: &[&str], desktop: bool) -> HostChild {
        self.spawn_host_env(args, desktop, &[])
    }

    fn spawn_host_env(&self, args: &[&str], desktop: bool, extra: &[(&str, &str)]) -> HostChild {
        let mut c = Command::new(env!("CARGO_BIN_EXE_board"));
        // board host 起的 agent 也在这个环境里跑 board：check、心跳的状态不能落到开发者机器的临时目录里
        isolate(&mut c, &self.s.home);
        c.args(args)
            .env("BOARD_URL", &self.s.url)
            .env("BOARD_TOKEN", &self.s.token)
            .env("BOARD_HOST_INTERVAL", "0.5")
            // 兜底设置的最小档是分钟：测试里一分钟 = 0.2 秒（`minute-ms` 文件，见 Rig::minute_ms），
            // 30 分钟、20 分钟才等得起。其他测试用默认的 60 秒，没有影响
            .env("BOARD_HOST_MINUTE_MS", self.minute_ms())
            .env("BOARD_BIN", env!("CARGO_BIN_EXE_board"))
            .env("FAKE_DIR", self.fake.parent().unwrap())
            .stdin(if desktop { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if desktop {
            c.env("BOARD_HOST_STDIN", "1");
        }
        // 放在最后：可以覆盖上面的默认值（例如上报间隔）
        c.envs(extra.iter().copied());
        HostChild { child: c.spawn().unwrap() }
    }

    /// 以 `test/maker` 执行（新建卡片、领取等）
    fn board(&self, args: &[&str]) -> Run {
        self.s.run("test/maker", args)
    }

    fn workspace(&self) -> Value {
        let mut res = ureq::get(format!("{}/api/workspace", self.s.url))
            .header("authorization", format!("Bearer {}", self.s.token))
            .call()
            .unwrap();
        serde_json::from_str(&res.body_mut().read_to_string().unwrap()).unwrap()
    }

    fn show(&self, id: i64) -> Value {
        let r = self.board(&["show", &id.to_string(), "--json"]);
        assert_eq!(r.code, 0, "{}{}", r.out, r.err);
        r.json()
    }

    fn dispatch_log(&self, id: i64) -> Vec<String> {
        let store = board_core::Store::open(&self.s.db).unwrap();
        store.read(|r| r.dispatch_log(id)).unwrap()
    }

    /// 像界面一样 GET（会话 Cookie）：会话页这类只给界面的接口
    fn ui_get(&self, path: &str) -> Value {
        let sid = self.ui_session();
        let mut res = ureq::get(&format!("{}{path}", self.s.url)).header("cookie", format!("board_session={sid}")).call().unwrap();
        serde_json::from_str(&res.body_mut().read_to_string().unwrap()).unwrap()
    }

    /// 界面的登录会话：直接写进服务端的库，返回 Cookie 里的值
    fn ui_session(&self) -> &'static str {
        let sid = "test-ui-session";
        let hash: String = Sha256::digest(sid.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let store = board_core::Store::open(&self.s.db).unwrap();
        let now = board_core::now_ms();
        store
            .conn()
            .execute(
                "INSERT OR REPLACE INTO auth_sessions (hash, login, name, avatar, created_at, expires_at) VALUES (?1, 'buglan', 'buglan', '', ?2, ?3)",
                rusqlite::params![hash, now, now + 86_400_000],
            )
            .unwrap();
        sid
    }

    /// 像界面一样 POST（GitHub 会话 Cookie + `x-board-client`），只给界面上才有的接口（全部暂停、全部停止）用。
    /// 会话直接写进服务端的库：测试不经过 GitHub 登录
    fn ui_post(&self, path: &str, body: Value) -> Value {
        let sid = "test-ui-session";
        let hash: String = Sha256::digest(sid.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let store = board_core::Store::open(&self.s.db).unwrap();
        let now = board_core::now_ms();
        store
            .conn()
            .execute(
                "INSERT OR REPLACE INTO auth_sessions (hash, login, name, avatar, created_at, expires_at) VALUES (?1, 'buglan', 'buglan', '', ?2, ?3)",
                rusqlite::params![hash, now, now + 86_400_000],
            )
            .unwrap();
        drop(store);
        let mut res = ureq::post(&format!("{}{path}", self.s.url))
            .header("cookie", format!("board_session={sid}"))
            .header("x-board-client", "test")
            .send_json(body)
            .unwrap();
        serde_json::from_str(&res.body_mut().read_to_string().unwrap()).unwrap_or(Value::Null)
    }
}

/// 等 `f` 成立，`limit` 内没成立就失败。条件成立就立刻返回，`limit` 只在失败时才用满：
/// 本机负载高、CI 慢时事件来得晚，等「某件事发生」的上限不要卡得太紧（default/main#556）。
/// 条件要覆盖等完之后马上断言的内容，不要等 A 就断言 B
fn wait_until(what: &str, limit: Duration, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < limit, "{what}：{limit:?} 内没有发生");
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn activity(card: &Value) -> Vec<String> {
    card["activity"].as_array().unwrap().iter().map(|a| a["text"].as_str().unwrap_or_default().to_string()).collect()
}

fn ended(card: &Value, result: &str) -> bool {
    activity(card).iter().any(|t| t.starts_with(&format!("派发结束：{result}")))
}

/// 测试起的 board host：断言失败、提前 return 时没人调 `stop()`，Drop 负责结束它和它起的进程树。
/// 正常路径仍然走 `stop()`（先 SIGTERM、等退出、读输出），行为不变
struct HostChild {
    child: Child,
}

impl Deref for HostChild {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.child
    }
}

impl DerefMut for HostChild {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.child
    }
}

impl Drop for HostChild {
    fn drop(&mut self) {
        // 已经正常停过（`stop`、`wait_out`、或 host 自己退出）：不用再管
        if !matches!(self.child.try_wait(), Ok(None)) {
            return;
        }
        let pid = self.child.id();
        unsafe {
            libc_kill(pid as i32, 15);
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                _ => break,
            }
        }
        // SIGTERM 之后还没退出：连进程树一起 SIGKILL。先结束子进程，host 才不会再启动新的
        kill_descendants(pid, 9);
        unsafe {
            libc_kill(pid as i32, 9);
        }
        let _ = self.child.wait();
    }
}

/// 结束 pid 的所有后代（不含 pid 自己）。agent 用 setsid 自成一组，不能靠结束 host 的进程组覆盖；
/// 按父子关系逐个结束，顺序从深到浅
fn kill_descendants(pid: u32, sig: i32) {
    let Ok(mut sys) = sysinfo::System::new() else { return };
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let mut roots = vec![sysinfo::Pid::from_u32(pid)];
    let mut descendants = Vec::new();
    while !roots.is_empty() {
        let mut next = Vec::new();
        for (p, proc) in sys.processes() {
            if proc.parent().is_some_and(|parent| roots.contains(&parent)) {
                next.push(*p);
            }
        }
        descendants.extend(next.iter().copied());
        roots = next;
    }
    for p in descendants.into_iter().rev() {
        unsafe {
            libc_kill(p.as_u32() as i32, sig);
        }
    }
}

fn stop(mut c: HostChild) -> (i32, String) {
    unsafe {
        libc_kill(c.id() as i32, 15);
    }
    let o = wait_out(&mut c, Duration::from_secs(25));
    o
}

extern "C" {
    #[link_name = "kill"]
    fn libc_kill(pid: i32, sig: i32) -> i32;
}

fn wait_out(c: &mut Child, limit: Duration) -> (i32, String) {
    let t = Instant::now();
    loop {
        if let Some(s) = c.try_wait().unwrap() {
            let mut out = String::new();
            use std::io::Read;
            if let Some(mut o) = c.stdout.take() {
                let _ = o.read_to_string(&mut out);
            }
            if let Some(mut e) = c.stderr.take() {
                let _ = e.read_to_string(&mut out);
            }
            return (s.code().unwrap_or(-1), out);
        }
        assert!(t.elapsed() < limit, "board host 没有在 {limit:?} 内退出");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn log_file(home: &Path, id: i64) -> PathBuf {
    home.join(".board").join("host").join("logs").join(format!("{id}.log"))
}

/// 用访问令牌 GET 一个接口：返回（状态码，正文）
fn get_raw(url: &str, token: &str) -> (u16, String) {
    let a: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut res = a.get(url).header("authorization", format!("Bearer {token}")).call().unwrap();
    (res.status().as_u16(), res.body_mut().read_to_string().unwrap())
}

#[test]
fn host_runs_dispatches_end_to_end() {
    let rig = Rig::new();
    for t in ["一", "二", "三", "四", "五"] {
        assert_eq!(rig.board(&["new", t]).code, 0);
    }
    let host = rig.host("mbp");
    wait_until("mbp 上线", Duration::from_secs(20), || {
        rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true))
    });
    let ws = rig.workspace();
    let h = &ws["hosts"][0];
    assert_eq!(h["max"], 1);
    let agents = h["agents"].as_array().unwrap();
    assert!(agents.iter().any(|a| a["id"] == "claude" && a["found"] == true && a["version"] == "9.9.9 (fake)"), "{agents:?}");
    assert!(agents.iter().any(|a| a["id"] == "codex" && a["found"] == false), "PATH 里没有的 agent 显示为没找到");
    assert_eq!(h["agent"], "claude", "dsh 没找到时，默认 agent 是下一个找到的");
    // 资源（PRD §9.1「资源」）：上报里带着这台机器真实的核数、内存、磁盘
    wait_until("mbp 上报资源", Duration::from_secs(15), || !rig.workspace()["hosts"][0]["res"].is_null());
    let res = rig.workspace()["hosts"][0]["res"].clone();
    assert!(res["cpu"]["cores"].as_u64().unwrap_or(0) > 0, "{res}");
    assert!(res["mem"]["total"].as_u64().unwrap_or(0) > 0, "{res}");
    assert!(res["disks"].as_array().is_some_and(|d| !d.is_empty()), "{res}");
    assert!(res["at"].as_i64().unwrap_or(0) > 0 && res.get("age").is_none(), "{res}");

    // 同名的第二个 host：HOST_NAME_TAKEN
    let mut second = rig.host_gives_up("mbp");
    let (code, out) = wait_out(&mut second, Duration::from_secs(10));
    assert_eq!(code, 1);
    assert!(out.contains("HOST_NAME_TAKEN"), "{out}");

    // 校验
    let r = rig.board(&["dispatch", "5", "--host", "mbp", "--agent", "codex", "--json"]);
    assert_eq!(r.error_code(), "AGENT_NOT_ON_HOST");
    let r = rig.board(&["dispatch", "5", "--host", "nope", "--json"]);
    assert_eq!(r.error_code(), "NO_SUCH_HOST");

    // 交审：持有者是 mbp/opus-5.5（<机器名>/<模型名>，模型名是 Claude Code 配置文件里现在的），
    // 日志写到 ~/.board/host/logs/，上传到服务端
    rig.mode("review");
    // 共用环境变量：全局的、这个项目覆盖的、一个密钥（派发时 board host 按项目现取）
    rig.ui_post("/api/env", serde_json::json!({ "key": "SHARED_ORG", "value": "acme" }));
    rig.ui_post("/api/env", serde_json::json!({ "key": "SHARED_ORG", "project": "default", "value": "acme-default" }));
    rig.ui_post("/api/env", serde_json::json!({ "key": "SHARED_TOKEN", "value": "sk-shared-123456", "secret": true }));
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let d1 = r.json()["id"].as_i64().unwrap();
    wait_until("#1 交审", Duration::from_secs(15), || ended(&rig.show(1), "已交审"));
    let c1 = rig.show(1);
    assert_eq!(c1["column"], "review");
    assert!(activity(&c1).iter().any(|t| t.contains("以 mbp/opus-5.5 领取")), "{:?}", activity(&c1));
    let local = std::fs::read_to_string(log_file(&rig.s.home, d1)).unwrap();
    assert!(local.contains("prompt: /board-skills 开始执行 default项目之中的main白板中的#1任务"), "{local}");
    assert!(local.contains("BOARD_AS=mbp/opus-5.5，BOARD_HOST=mbp"), "派发提示词里带上 board host 身份：{local}");
    assert!(local.contains("as: mbp/opus-5.5 host: mbp board: default/main"), "{local}");
    assert!(local.contains("shared: acme-default sk-shared-123456 gone gone"), "agent 拿到这个项目生效的共用环境变量：{local}");
    assert!(rig.dispatch_log(d1).iter().any(|l| l == "交审了"));
    let up = rig.dispatch_log(d1);
    assert!(up.iter().any(|l| l == "shared: acme-default <已隐藏> gone gone"), "上传前遮掉共用环境变量里的密钥：{up:?}");
    assert!(local.contains("config: ok"), "BOARD_CONFIG 指向这次派发的配置文件：{local}");
    assert!(local.contains("exe: ok"), "BOARD_EXE 是 board 自己的路径：{local}");
    assert!(!local.contains("续轮"), "交审之后才结束这一轮：不续（#454）：{local}");
    let run = rig.s.home.join(".board").join("host").join("run").join("mbp");
    assert!(!run.join(format!("{d1}.toml")).exists(), "派发结束后删掉它的配置文件");

    // 崩溃：移到需人工校验，评论里有退出码和日志最后几行
    rig.mode("crash");
    assert_eq!(rig.board(&["dispatch", "2", "--host", "mbp"]).code, 0);
    wait_until("#2 异常退出", Duration::from_secs(15), || ended(&rig.show(2), "异常退出"));
    let c2 = rig.show(2);
    assert_eq!(c2["column"], "check");
    assert!(activity(&c2).iter().any(|t| t.contains("退出码 3") && t.contains("boom")), "{:?}", activity(&c2));

    // 最多 1 个会话：#3 在跑时派发 #4 排队，别的 agent 领 #4 报 DISPATCHED
    rig.mode("sleep");
    assert_eq!(rig.board(&["dispatch", "3", "--host", "mbp"]).code, 0);
    wait_until("#3 开始", Duration::from_secs(20), || rig.show(3)["holder"] == "mbp/opus-5.5");
    assert_eq!(rig.board(&["dispatch", "4", "--host", "mbp"]).code, 0);
    assert_eq!(rig.board(&["claim", "4", "--json"]).error_code(), "DISPATCHED");
    std::thread::sleep(Duration::from_secs(1));
    assert!(rig.show(4)["holder"].is_null(), "没有空位，#4 排队");

    // 停止 #3：进程结束，#3 移到需人工校验；#4 接着开始
    let r = rig.board(&["dispatch", "3", "--cancel"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    wait_until("#3 已停止", Duration::from_secs(15), || ended(&rig.show(3), "已停止"));
    assert_eq!(rig.show(3)["column"], "check");
    // 上一个会话离线后名字复用
    wait_until("#4 开始", Duration::from_secs(20), || rig.show(4)["holder"] == "mbp/opus-5.5");

    // Ctrl+C（SIGTERM）：先停掉 #4，再离线
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert!(ended(&rig.show(4), "已停止"), "{:?}", activity(&rig.show(4)));
    assert!(rig.workspace()["hosts"][0]["online"] == false);
}

/// 机器对话：服务端随任务下发 ChatTask，board host 启动 `board acp --chat`，回报 took、idle；
/// 第二轮 agent 自己退出时回报 exit（这一轮记一条出错，对话留着）
#[test]
fn host_runs_chat_and_reports_took_idle_exit() {
    let rig = Rig::new();
    let host = rig.host("mbp");
    rig.online("mbp");
    rig.mode("chat");
    let c = {
        let mut store = board_core::Store::open(&rig.s.db).unwrap();
        store
            .write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.chat_start("mbp", None, Some("claude"), None, "第一轮", "lan"))
            .unwrap()
    };
    let id = c.id;
    let host_id = c.host_id;
    let read_chat = || {
        let store = board_core::Store::open(&rig.s.db).unwrap();
        store.read(|r| r.chat(id)).unwrap()
    };
    wait_until("对话第一轮结束", Duration::from_secs(20), || read_chat().turn == "idle");
    wait_until("第一轮输出到达", Duration::from_secs(20), || {
        let store = board_core::Store::open(&rig.s.db).unwrap();
        store
            .read(|r| r.chat_view(id, 0))
            .unwrap()
            .events
            .iter()
            .any(|e| e.kind == "message" && e.text.as_deref() == Some("第一轮回答"))
    });
    let acp: Option<String> = {
        let store = board_core::Store::open(&rig.s.db).unwrap();
        store.conn().query_row("SELECT acp FROM chats WHERE id = ?1", [id], |r| r.get(0)).unwrap()
    };
    assert_eq!(acp.as_deref(), Some("s1"), "回报了 ACP 会话");
    let tasks = {
        let store = board_core::Store::open(&rig.s.db).unwrap();
        store.read(|r| r.chat_tasks(host_id)).unwrap()
    };
    assert!(tasks.is_empty(), "took 清掉了消息，idle 让这一轮结束：{tasks:?}");

    {
        let mut store = board_core::Store::open(&rig.s.db).unwrap();
        store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.chat_prompt(id, "第二轮")).unwrap();
    }
    wait_until("第二轮因 agent 退出结束", Duration::from_secs(20), || {
        let store = board_core::Store::open(&rig.s.db).unwrap();
        let v = store.read(|r| r.chat_view(id, 0)).unwrap();
        v.chat.turn == "idle"
            && v.events
                .iter()
                .any(|e| e.kind == "error" && e.text.as_deref().is_some_and(|t| t.contains("agent 进程退出了（退出码 0）") && t.contains("这一轮没做完")))
    });
    let tasks = {
        let store = board_core::Store::open(&rig.s.db).unwrap();
        store.read(|r| r.chat_tasks(host_id)).unwrap()
    };
    assert!(tasks.is_empty(), "exit 结束了没做完的这一轮：{tasks:?}");

    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(&format!("对话 #{id}：agent 退出（退出码 0）")), "{out}");
}

/// #806：机器对话的 agent 在 board wait 里等得比「没输出多久算卡住」久，这一轮不会被停；wait 被杀掉、之后真的卡住了，
/// 照样到时间停
#[test]
fn board_wait_in_a_chat_is_not_a_hang() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    rig.minute_ms_short();
    rig.ws_ready();
    let ws = format!("--workspace={}", rig.ws().display());
    let host = rig.spawn_host_env(&["host", "--name", "mbp", &ws], false, &[("BOARD_HEARTBEAT_INTERVAL", "0.2")]);
    rig.online("mbp");
    // 没输出 10 分钟（2 秒）算卡住；第一次 wait 等 6 秒，第二次一直等
    rig.set_host("mbp", serde_json::json!({ "idleRun": 10, "maxRun": 0 }));
    let file = |name: &str| rig.fake.with_file_name(name);
    let conn = format!("export BOARD_URL='{}' BOARD_TOKEN='{}' BOARD_AS=chat/agent BOARD=default/main\n", rig.s.url, rig.s.token);
    std::fs::write(file("conn"), conn).unwrap();
    rig.mode("chatwait");
    let id = board_core::Store::open(&rig.s.db)
        .unwrap()
        .write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.chat_start("mbp", None, Some("claude"), None, "等 #1 的留言", "lan"))
        .unwrap()
        .id;
    let stopped = || {
        let v = board_core::Store::open(&rig.s.db).unwrap().read(|r| r.chat_view(id, 0)).unwrap();
        v.events.iter().any(|e| e.kind == "error" && e.text.as_deref().is_some_and(|t| t.contains("10 分钟没有任何输出，board host 停止了这一轮")))
    };
    wait_until("第一次 wait 等到超时", Duration::from_secs(40), || file("waited").exists() || stopped());
    assert!(!stopped(), "等留言不算卡住");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file("waited")).unwrap()).unwrap();
    assert_eq!((&v["timeout"], &v["warning"]), (&true.into(), &Value::Null), "{v}");
    // 第二次更新标记（0.2 秒一次）15 次以上：没输出已经超过 2 秒，还没被停
    let mark = rig.s.home.join(".board").join("host").join("run").join("mbp").join(format!("chat-{id}.wait"));
    wait_until("第二次 wait 一直在更新标记", Duration::from_secs(20), || {
        file("waited").metadata().unwrap().modified().unwrap().elapsed().unwrap() > Duration::from_secs(3)
            && std::fs::read_to_string(&mark).is_ok_and(|s| s.trim().split(' ').nth(1).and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n >= 15))
    });
    assert!(!stopped());
    // 杀掉 wait，agent 从此不动
    std::fs::write(file("go"), "").unwrap();
    wait_until("真的卡住了被停", Duration::from_secs(40), stopped);
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert!(!mark.exists(), "对话进程结束后删掉标记");
}

/// 未整理里的条目派给 agent 拆解（PRD §9.1）：不领取、不移动；按建出的子卡数记「已拆解」「不用拆」，退出码非 0 记「异常退出」
/// 卡片 #454：agent 结束这一轮时卡片还在它手里（没交审、没交给人），board host 给做卡的派发带 `--extra-turns`，
/// board acp 查到名字还持有卡片，在同一个会话里续一轮；续的这一轮交审，派发结果「已交审」
#[test]
fn a_turn_that_ends_with_the_card_still_held_is_continued() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "做卡"]).code, 0);
    let host = rig.host("mbp");
    rig.online("mbp");
    rig.mode("nudge");
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let d1 = r.json()["id"].as_i64().unwrap();
    wait_until("#1 交审", Duration::from_secs(20), || ended(&rig.show(1), "已交审"));
    let local = std::fs::read_to_string(log_file(&rig.s.home, d1)).unwrap();
    assert!(local.contains("↻ 第 1 次续轮（最多 3 次）：default/main#1 还由 mbp/opus-5.5 持有"), "{local}");
    assert!(local.contains("续轮：这一轮结束了，但你还持有 default/main#1「做卡」"), "续轮的提示词发到同一个会话：{local}");
    assert!(!local.contains("第 2 次续轮"), "交审之后不再续：{local}");
    assert!(rig.dispatch_log(d1).iter().any(|l| l == "交审了"));
    stop(host);
}

#[test]
fn host_splits_inbox_entries() {
    let rig = Rig::new();
    for t in ["需求一", "需求二", "需求三"] {
        assert_eq!(rig.board(&["new", t, "--inbox"]).code, 0);
    }
    let host = rig.host("mbp");
    wait_until("mbp 上线", Duration::from_secs(20), || {
        rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true))
    });
    let split_ended = |id: i64, what: &str| activity(&rig.show(id)).iter().any(|t| t.starts_with(&format!("拆解结束：{what}")));

    // 拆出两张：#1 一直在未整理、没人持有；两张新条目拆自 #1
    rig.mode("split2");
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    assert_eq!(r.json()["kind"], "split");
    let d1 = r.json()["id"].as_i64().unwrap();
    wait_until("#1 已拆解", Duration::from_secs(15), || split_ended(1, "已拆解"));
    let c1 = rig.show(1);
    assert_eq!((c1["column"].as_str(), c1["holder"].is_null()), (Some("inbox"), true), "拆解不领取、不移动");
    assert_eq!(c1["split_into"], serde_json::json!([4, 5]));
    for id in [4, 5] {
        let c = rig.show(id);
        assert_eq!((c["column"].as_str(), c["split_from"].as_i64()), (Some("inbox"), Some(1)));
    }
    assert!(activity(&c1).iter().any(|t| t == "拆成了两张"), "{:?}", activity(&c1));
    let local = std::fs::read_to_string(log_file(&rig.s.home, d1)).unwrap();
    assert!(local.contains("prompt: /board-skills 拆解 default项目之中的main白板中的#1需求（board host 派发：BOARD_AS=mbp/opus-5.5，BOARD_HOST=mbp"), "{local}");
    assert!(local.contains("先按粒度预检") && local.contains("不要拆"), "粒度预检写在提示词里：{local}");

    // 一张也没建、退出 0：粒度预检判过，不用拆（default/main#306）
    rig.mode("split0");
    assert_eq!(rig.board(&["dispatch", "2", "--host", "mbp"]).code, 0);
    wait_until("#2 不用拆", Duration::from_secs(15), || split_ended(2, "不用拆"));
    assert_eq!(rig.show(2)["column"], "inbox");

    // 退出 3：异常退出，在原条目上评论退出码和最后几行输出，条目仍在未整理
    rig.mode("crash");
    assert_eq!(rig.board(&["dispatch", "3", "--host", "mbp"]).code, 0);
    wait_until("#3 异常退出", Duration::from_secs(15), || split_ended(3, "异常退出"));
    let c3 = rig.show(3);
    assert_eq!((c3["column"].as_str(), c3["holder"].is_null()), (Some("inbox"), true));
    assert!(activity(&c3).iter().any(|t| t.contains("退出码 3") && t.contains("boom")), "{:?}", activity(&c3));

    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}

/// 定时领取的会话接着做（board next）：N = 4、6 张卡、最多 1 个会话 → 第一个进程做 4 张，第二个做 2 张；每张各一条派发
#[test]
fn cron_session_does_several_cards() {
    let rig = Rig::new();
    for i in 1..=6 {
        assert_eq!(rig.board(&["new", &format!("卡{i}")]).code, 0);
    }
    rig.mode("session");
    let host = rig.host("mbp");
    wait_until("mbp 上线", Duration::from_secs(20), || {
        rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true))
    });
    assert_eq!(rig.workspace()["hosts"][0]["perSession"], 4);
    // 没有领取规则时不自动领取：加一条命中全部卡片的规则（不带「跳过」→ claude）
    let rule = board_core::ClaimRule { op: "not_in".into(), labels: vec!["跳过".into()], agent: "claude".into(), ..Default::default() };
    // 规则是全局的一份；这台机器打开自动接单（默认全天）后，在接单时段里持续领卡
    let patch = board_core::HostPatch { rules: Some(vec![rule]), auto: Some(true), ..Default::default() };
    let mut store = board_core::Store::open(&rig.s.db).unwrap();
    store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.create_label("default", "跳过", None, false)).unwrap();
    store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.host_update("mbp", &patch)).unwrap();
    // 旧版 board host 定时到点会调这个接口：现在什么也不做，但不能报错
    ureq::post(format!("{}/api/hosts/mbp/round", rig.s.url))
        .header("authorization", format!("Bearer {}", rig.s.token))
        .send_json(serde_json::json!({}))
        .unwrap();
    wait_until("6 张都交审", Duration::from_secs(60), || (1..=6).all(|i| rig.show(i)["column"] == "review"));
    wait_until("派发都结束", Duration::from_secs(20), || {
        let store = board_core::Store::open(&rig.s.db).unwrap();
        store.read(|r| r.active_dispatches()).unwrap().is_empty()
    });
    let store = board_core::Store::open(&rig.s.db).unwrap();
    let mut all = store.read(|r| r.host_recent(1, 50)).unwrap();
    all.sort_by_key(|d| d.id);
    assert_eq!(all.len(), 6, "每张卡各一条派发");
    assert!(all.iter().all(|d| d.result.as_deref() == Some("review")), "{all:?}");
    let sessions: Vec<i64> = all.iter().map(|d| d.session).collect();
    assert_eq!(sessions, vec![all[0].id, all[0].id, all[0].id, all[0].id, all[4].id, all[4].id], "4 张一个进程，剩下 2 张换新进程");
    // 进程的输出记到当时正在做的那张卡的派发上
    assert!(rig.dispatch_log(all[1].id).iter().any(|l| l == &format!("交审了 #{}", all[1].card)), "{:?}", rig.dispatch_log(all[1].id));
    assert!(activity(&rig.show(all[1].card)).iter().any(|t| t.contains("接着做（定时，这个会话的第 2 张")));
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}

#[test]
fn end_response_failure_is_retried_with_real_exit_code() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let host = rig.host("mbp");
    wait_until("mbp 上线", Duration::from_secs(20), || {
        rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true))
    });
    rig.mode("crash");
    // 第一次 /end 返回 502（服务端重启、反向代理抖动）：host 不能丢掉这次结束，
    // 下一次上报仍然要把真实退出码和日志最后 20 行报上去，而不是「没有找到 agent 进程」。
    rig.s.state.fail_next_end();
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let id = r.json()["id"].as_i64().unwrap();
    wait_until("#1 异常退出", Duration::from_secs(20), || ended(&rig.show(1), "异常退出"));
    let c = rig.show(1);
    assert_eq!(c["column"], "check");
    let texts = activity(&c);
    assert!(texts.iter().any(|t| t.contains("退出码 3") && t.contains("boom")), "要按真实退出码结束：{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("没有找到 agent 进程")), "不能按「找不到进程」结束：{texts:?}");
    assert!(rig.dispatch_log(id).iter().any(|l| l == "boom"), "日志最后 20 行要上报");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}

/// 卡片 #668：agent 报额度用完 → board acp 退出码 4、写额度文件 → board host 随结束上报 → 服务端记「额度用完」，
/// 卡片回到待办，这台机器上这个 agent 暂停到 1 小时后（没有重置时间），机器信息里带着最近一次的额度
#[test]
fn quota_exhausted_is_reported_and_the_card_goes_back() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let host = rig.host("mbp");
    wait_until("mbp 上线", Duration::from_secs(20), || {
        rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true))
    });
    rig.mode("quota");
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    wait_until("#1 额度用完", Duration::from_secs(20), || ended(&rig.show(1), "额度用完"));
    let c = rig.show(1);
    assert_eq!((c["column"].as_str(), c["holder"].as_str()), (Some("todo"), None), "{c}");
    let texts = activity(&c);
    assert!(texts.iter().any(|t| t.starts_with("mbp 上 ") && t.contains("的额度用完，") && t.contains("You've hit your usage limit")), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("退出码 4")), "{texts:?}");
    let ws = rig.workspace();
    let h = ws["hosts"].as_array().unwrap().iter().find(|x| x["name"] == "mbp").unwrap().clone();
    let a = h["agents"].as_array().unwrap().iter().find(|a| a["quota"].is_object()).unwrap_or_else(|| panic!("{h}")).clone();
    assert_eq!(a["quota"]["exhausted"], true, "{a}");
    assert!(a["quota_until"].as_i64().is_some(), "{a}");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}

/// 官方订阅的额度：跑卡时 agent 推的额度，board host 在派发期间就报上去（不等派发结束）；人点「刷新」，board host 用
/// `board acp --usage /usage` 查一次（假 agent 像 Claude Code 那样本地答额度文字），查到的两个窗口随上报带回
#[test]
fn quota_is_reported_while_running_and_on_refresh() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let host = rig.host("mbp");
    let claude = || {
        let ws = rig.workspace();
        let h = ws["hosts"].as_array().and_then(|h| h.iter().find(|x| x["name"] == "mbp").cloned()).unwrap_or(Value::Null);
        h["agents"].as_array().and_then(|a| a.iter().find(|a| a["id"] == "claude").cloned()).unwrap_or(Value::Null)
    };
    wait_until("mbp 上线、报会查额度", Duration::from_secs(20), || claude()["quota_probe"] == true);
    rig.mode("rate");
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    wait_until("跑卡时就报上额度", Duration::from_secs(30), || claude()["quota"]["windows"].as_array().is_some_and(|w| w.len() == 2));
    assert_eq!(rig.show(1)["column"], "doing", "派发还在跑");
    let q = claude()["quota"].clone();
    assert_eq!((q["windows"][0]["used"].as_i64(), q["windows"][1]["used"].as_i64()), (Some(39), Some(57)), "{q}");
    std::fs::write(rig.fake.parent().unwrap().join("go"), "").unwrap();
    wait_until("#1 交审", Duration::from_secs(20), || ended(&rig.show(1), "已交审"));
    // 点「刷新」
    {
        let mut store = board_core::Store::open(&rig.s.db).unwrap();
        store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.host_quota_ask("mbp", "claude")).unwrap();
    }
    wait_until("刷新查到额度", Duration::from_secs(40), || claude()["quota"]["windows"][0]["used"] == 43);
    let a = claude();
    assert_eq!(a["quota"]["windows"][1]["used"], 58, "{a}");
    assert!(a["quota_fail"].is_null(), "{a}");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}

/// 卡片 #667：board host 启动时问 agent 自己用的身份（`board acp --auth only`）上报；按「官方订阅」派发时 board acp 开会话前
/// 再确认一次：派发前机器上换成了 API key（board host 还不知道），就出错结束、写明身份，不开会话。
/// 卡片 #669：身份里带着账号的邮箱上报；派发时 agent 推来的身份里也有邮箱，本机日志、上传的日志里都去掉
#[test]
fn host_reports_auth_and_subscription_dispatch_checks_it_again() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    assert_eq!(rig.board(&["new", "二"]).code, 0);
    let auth = rig.fake.parent().unwrap().join("auth");
    std::fs::write(&auth, r#"{"kind":"account","label":"Claude Max","account":{"email":"me@example.com","plan":"max"}}"#).unwrap();
    let host = rig.host("mbp");
    let claude_auth = || {
        let ws = rig.workspace();
        let h = ws["hosts"].as_array().and_then(|h| h.iter().find(|x| x["name"] == "mbp").cloned()).unwrap_or(Value::Null);
        h["agents"].as_array().and_then(|a| a.iter().find(|a| a["id"] == "claude").cloned()).map(|a| a["auth"].clone()).unwrap_or(Value::Null)
    };
    wait_until("mbp 报 Claude Code 的身份", Duration::from_secs(30), || claude_auth()["label"] == "Claude Max");
    assert_eq!(claude_auth(), serde_json::json!({ "kind": "account", "label": "Claude Max", "plan": "max", "email": "me@example.com" }), "邮箱随身份上报");
    {
        let mut store = board_core::Store::open(&rig.s.db).unwrap();
        let role = board_core::profiles::Profile { name: "订阅".into(), agent: "claude".into(), provider: board_core::profiles::SUBSCRIPTION.into(), ..Default::default() };
        store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.profile_put(&role, "buglan")).unwrap();
    }
    // 是订阅：照常跑完；agent 推来的身份里的邮箱不进日志
    rig.mode("review");
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--profile", "订阅", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let d1 = r.json()["id"].as_i64().unwrap();
    wait_until("#1 交审", Duration::from_secs(30), || ended(&rig.show(1), "已交审"));
    let local = std::fs::read_to_string(log_file(&rig.s.home, d1)).unwrap();
    assert!(local.contains("_auth/status_update") && local.contains("Claude Max"), "{local}");
    assert!(!local.contains("me@example.com"), "本机日志里没有邮箱：{local}");
    let uploaded = rig.dispatch_log(d1);
    assert!(uploaded.iter().any(|l| l == "交审了") && !uploaded.iter().any(|l| l.contains("me@example.com")), "{uploaded:?}");
    assert!(activity(&rig.show(1)).iter().all(|t| !t.contains("me@example.com")));
    std::fs::write(&auth, r#"{"kind":"api_key","label":"Anthropic API key","detail":"ANTHROPIC_API_KEY"}"#).unwrap();
    let r = rig.board(&["dispatch", "2", "--host", "mbp", "--profile", "订阅", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let d = r.json()["id"].as_i64().unwrap();
    wait_until("#2 异常退出", Duration::from_secs(30), || ended(&rig.show(2), "异常退出"));
    let texts = activity(&rig.show(2));
    assert!(texts.iter().any(|t| t.contains("用的不是订阅：Anthropic API key（ANTHROPIC_API_KEY），没有开会话")), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("订阅（Claude Code · 官方订阅）")), "{texts:?}");
    let log = std::fs::read_to_string(log_file(&rig.s.home, d)).unwrap();
    assert!(!log.contains("\"method\":\"session/new\""), "不开会话：{log}");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}

/// 卡片 #199：agent 把令牌和密钥打到标准输出、标准错误里，上传到服务端的日志和异常退出评论里都只有
/// `<已隐藏>`，本机日志文件里是原文
#[test]
fn tokens_are_redacted_before_upload_but_kept_locally() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let host = rig.host("mbp");
    wait_until("mbp 上线", Duration::from_secs(20), || {
        rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true))
    });
    rig.mode("leak");
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let id = r.json()["id"].as_i64().unwrap();
    wait_until("#1 异常退出", Duration::from_secs(20), || ended(&rig.show(1), "异常退出"));
    let token = rig.s.token.clone();
    let gh = "ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    // 服务端保存的日志：令牌原文一处不留
    let log = rig.dispatch_log(id);
    assert!(log.iter().any(|l| l == "BOARD_TOKEN=<已隐藏>"), "{log:?}");
    assert!(log.iter().any(|l| l == "Authorization: Bearer <已隐藏>"), "{log:?}");
    assert!(log.iter().any(|l| l == "key <已隐藏>"), "ghp_ 也要隐藏：{log:?}");
    assert!(!log.iter().any(|l| l.contains(&token) || l.contains(gh)), "服务端日志里不能有令牌、密钥原文：{log:?}");
    // 异常退出评论里的「日志最后 20 行」同样脱敏
    let c = rig.show(1);
    let texts = activity(&c);
    // 「开始第 1 次（……判定异常退出）」也带这几个字：找 agent 异常退出的那条评论
    let comment = texts.iter().find(|t| t.starts_with("agent 异常退出")).unwrap_or_else(|| panic!("{texts:?}"));
    assert!(!comment.contains(&token) && !comment.contains(gh), "评论里不能有令牌、密钥原文：{comment}");
    assert!(comment.contains("<已隐藏>"), "{comment}");
    // 本机日志保留原文
    let local = std::fs::read_to_string(log_file(&rig.s.home, id)).unwrap();
    assert!(local.contains(&format!("BOARD_TOKEN={token}")), "本机日志保留原文：{local}");
    assert!(local.contains(gh), "{local}");
    // 本机日志只有自己能读（0600）
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(log_file(&rig.s.home, id)).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}

/* ------------------------------ 不留下失控的 agent ------------------------------ */

/// 进程还在跑（僵尸算不在：容器里的 1 号进程不一定回收孤儿）
fn running(pid: i32) -> bool {
    let o = Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().unwrap();
    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
    !s.is_empty() && !s.starts_with('Z')
}

impl Rig {
    /// 假 agent 写下的进程号（`agent.pid`、`child.pid`）
    fn pid(&self, file: &str) -> i32 {
        let p = self.fake.parent().unwrap().join(file);
        wait_until(&format!("{file} 写好"), Duration::from_secs(15), || {
            std::fs::read_to_string(&p).is_ok_and(|s| s.trim().parse::<i32>().is_ok())
        });
        std::fs::read_to_string(&p).unwrap().trim().parse().unwrap()
    }

    fn online(&self, name: &str) {
        wait_until(&format!("{name} 上线"), Duration::from_secs(20), || {
            self.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == name && x["online"] == true))
        });
    }

    /// 派发 #id 给 mbp，等 agent 开始，返回派发 ID
    fn dispatch_running(&self, id: i64) -> i64 {
        let r = self.board(&["dispatch", &id.to_string(), "--host", "mbp", "--json"]);
        assert_eq!(r.code, 0, "{}{}", r.out, r.err);
        wait_until(&format!("#{id} 开始"), Duration::from_secs(15), || self.show(id)["holder"] == "mbp/opus-5.5");
        r.json()["id"].as_i64().unwrap()
    }
}

/// 标准输出的读端已经关了（`board host | head -n 1`、终端已关）：打印失败不能 panic，
/// SIGTERM 时照样结束 agent、上报「已停止」、离线
#[test]
fn closed_stdout_does_not_leave_agents() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let mut host = rig.host("mbp");
    rig.online("mbp");
    drop(host.stdout.take());
    rig.mode("sleep");
    rig.dispatch_running(1);
    let agent = rig.pid("agent.pid");
    assert!(running(agent));
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("panicked"), "{out}");
    assert!(ended(&rig.show(1), "已停止"), "{:?}", activity(&rig.show(1)));
    assert!(!running(agent), "agent 要被结束");
    assert!(rig.workspace()["hosts"][0]["online"] == false);
}

/// 卡片 #436：测试断言失败、提前 return 时没人调 `stop()`，Drop 要结束已经启动的 board host 和它的进程树
#[test]
fn failed_test_ends_the_host_and_its_agent() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let host = rig.host("mbp");
    rig.online("mbp");
    rig.mode("sleep");
    rig.dispatch_running(1);
    let host_pid = host.id() as i32;
    let agent = rig.pid("agent.pid");
    assert!(running(host_pid) && running(agent));

    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _host = host;
        panic!("模拟测试断言失败");
    }));
    assert!(failed.is_err());
    wait_until("留下的 board host 和 agent 都被结束", Duration::from_secs(15), || {
        !running(host_pid) && !running(agent)
    });
}

/// Drop 的兜底：SIGTERM 之后还在的进程要连它的子进程一起 SIGKILL
#[test]
fn drop_kills_a_tree_that_ignores_sigterm() {
    let tmp = tempfile::tempdir().unwrap();
    let pidfile = tmp.path().join("child.pid");
    let mut c = Command::new("sh");
    c.args(["-c", "trap '' TERM; sleep 60 & echo $! > \"$PIDFILE\"; wait"])
        .env("PIDFILE", &pidfile)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let host = HostChild { child: c.spawn().unwrap() };
    let pid = host.id() as i32;
    let child = wait_pid(&pidfile);
    assert!(running(pid) && running(child), "SIGTERM 之前都在跑");

    let begun = Instant::now();
    drop(host);
    assert!(begun.elapsed() >= Duration::from_secs(2), "SIGTERM 被忽略了，等到时限才 SIGKILL");
    wait_until("整棵进程树被结束", Duration::from_secs(5), || !running(pid) && !running(child));
}

fn wait_pid(path: &Path) -> i32 {
    wait_until("子进程号写好", Duration::from_secs(20), || {
        std::fs::read_to_string(path).is_ok_and(|s| s.trim().parse::<i32>().is_ok())
    });
    std::fs::read_to_string(path).unwrap().trim().parse().unwrap()
}

/// host 被 kill -9 后同名重启：上一个进程留下的 agent 在启动后被结束
#[test]
fn restart_after_kill9_ends_left_agents() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let mut host = rig.host("mbp");
    rig.online("mbp");
    rig.mode("sleep");
    rig.dispatch_running(1);
    let agent = rig.pid("agent.pid");
    unsafe {
        libc_kill(host.id() as i32, 9);
    }
    host.wait().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(running(agent), "kill -9 之后 agent 还在跑（没人管）");
    let again = rig.host("mbp");
    wait_until("留下的 agent 被结束", Duration::from_secs(20), || !running(agent));
    let (code, out) = stop(again);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("结束上一次留下的 agent：default/main#1"), "{out}");
}

/// 关掉 A 的标准输入后立刻用同一个名字起 B：A 还在结束 agent、名字还占着，B 等它退出后上线
#[test]
fn new_host_waits_for_the_previous_host_to_finish() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let repo = rig.ws_ready();
    let cfg = rig.s.home.join(".board").join("config.toml");
    let base = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(&cfg, format!("{base}\n[host]\nname = \"mbp\"\nworkspace = \"{}\"\n", repo.parent().unwrap().display())).unwrap();
    let mut first = rig.host_desktop();
    let stdin = first.stdin.take().unwrap();
    rig.online("mbp");
    rig.mode("stubborn");
    rig.dispatch_running(1);
    // 卡片被领取时 agent 可能还没起来（还在准备代码），起来了也可能还没执行到 `trap '' TERM`：这时关标准输入，
    // agent 收到 SIGTERM 马上退出，旧 host 跟着很快退出，下面的断言就看运气。等它写下 agent.pid（在 trap 之后）再关（#771）
    let agent = rig.pid("agent.pid");
    assert!(running(agent));
    let pidfile = rig.s.home.join(".board").join("host").join("mbp.pid");
    let instance = |p: &Path| std::fs::read_to_string(p).ok().and_then(|s| s.split_whitespace().nth(2).map(str::to_string));
    let before = instance(&pidfile).expect("旧 host 的 pid 文件");
    drop(stdin);
    std::thread::sleep(Duration::from_millis(300));
    assert!(first.try_wait().unwrap().is_none(), "旧 host 还在结束 agent");

    let mut second = rig.host("mbp");
    wait_until("新 host 接回名字", Duration::from_secs(40), || {
        instance(&pidfile).is_some_and(|i| i != before)
            && rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true))
    });
    assert!(second.try_wait().unwrap().is_none(), "第二个 host 不能在等旧 host 时退出");
    let (code, out) = wait_out(&mut first, Duration::from_secs(20));
    assert_eq!(code, 0, "{out}");
    let (code, out) = stop(second);
    assert_eq!(code, 0, "{out}");
}

/// 在后台逐行读 board host 的标准输出：测试中途就看得到它打印了什么
fn collect(out: std::process::ChildStdout) -> std::sync::Arc<std::sync::Mutex<String>> {
    let buf = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let b = buf.clone();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            let mut b = b.lock().unwrap();
            b.push_str(&line);
            b.push('\n');
        }
    });
    buf
}

/// #765：和服务端之间断网，上报、取任务连续 3 次 UNREACHABLE 就重建 HTTP 客户端（一直断着时接着重建，但只打印一次）；
/// 恢复后不用重启 board host 就重新连上，正在跑的 agent、派发、持有的卡片都不动
#[test]
fn host_rebuilds_its_client_after_repeated_failures_and_comes_back() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let proxy = Proxy::start(&rig.s.url);
    rig.ws_ready();
    let ws = format!("--workspace={}", rig.ws().display());
    let mut host = rig.spawn_host_env(&["host", "--name", "mbp", &ws], false, &[("BOARD_URL", &proxy.url)]);
    let out = collect(host.stdout.take().unwrap());
    rig.online("mbp");
    rig.mode("sleep");
    rig.dispatch_running(1);
    let agent = rig.pid("agent.pid");
    let pid = host.id();

    proxy.down();
    wait_until("连续连不上后重建连接", Duration::from_secs(20), || out.lock().unwrap().contains("重建和服务端的连接"));
    // 上报每 0.5 秒一次：再断 3 秒，期间又重建了几次，只打印第一次
    std::thread::sleep(Duration::from_secs(3));
    proxy.up();
    wait_until("恢复连接", Duration::from_secs(20), || out.lock().unwrap().contains("和服务端恢复连接"));
    let text = out.lock().unwrap().clone();
    assert!(text.contains("UNREACHABLE"), "{text}");
    assert!(text.contains("连续 3 次连不上服务端，重建和服务端的连接"), "{text}");
    assert_eq!(text.matches("重建和服务端的连接").count(), 1, "{text}");
    // 没有重启：还是同一个进程，agent 没被结束，卡片还由这次派发的名字持有，机器在线
    assert!(matches!(host.try_wait(), Ok(None)) && host.id() == pid, "board host 不退出：{text}");
    assert!(running(agent), "agent 不结束：{text}");
    assert_eq!(rig.show(1)["holder"], "mbp/opus-5.5");
    assert!(online(&rig, "mbp"));
    // 恢复之后还能正常干活：停止派发经新的客户端收到、执行、上报
    assert_eq!(rig.board(&["dispatch", "1", "--cancel"]).code, 0);
    wait_until("#1 已停止", Duration::from_secs(15), || ended(&rig.show(1), "已停止"));
    assert!(!running(agent));
    let (code, rest) = stop(host);
    assert_eq!(code, 0, "{rest}");
}

/// board host 被 kill -9 后，正在跑的 board acp 读到标准输入 EOF，几秒内取消并退出
#[test]
fn host_crash_cancels_a_running_dispatch() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let mut host = rig.host("mbp");
    rig.online("mbp");
    rig.mode("parent");
    let d = rig.dispatch_running(1);
    let procfile = rig.s.home.join(".board").join("host").join("run").join("mbp").join(format!("{d}.proc"));
    wait_until("派发的进程文件写好", Duration::from_secs(15), || procfile.exists());
    let acp = std::fs::read_to_string(&procfile).unwrap().split_whitespace().next().unwrap().parse::<i32>().unwrap();
    wait_until("agent 收到提示词", Duration::from_secs(15), || rig.fake.parent().unwrap().join("prompted").exists());

    unsafe {
        libc::kill(host.id() as i32, 9);
    }
    host.wait().unwrap();
    wait_until("board acp 取消这一轮", Duration::from_secs(15), || rig.fake.parent().unwrap().join("cancelled").exists());
    wait_until("agent 和 board acp 都退出", Duration::from_secs(15), || !running(rig.pid("agent.pid")) && !running(acp));
}

/// 有派发在跑时同名再启动一个：第二个报 HOST_NAME_TAKEN，不删第一个的派发配置文件
#[test]
fn second_host_keeps_first_hosts_run_files() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let host = rig.host("mbp");
    rig.online("mbp");
    rig.mode("sleep");
    let d = rig.dispatch_running(1);
    let run = rig.s.home.join(".board").join("host").join("run").join("mbp");
    // 服务端记下持有者之后 host 才启动 agent：等它写好
    wait_until("派发的配置和进程文件写好", Duration::from_secs(20), || {
        run.join(format!("{d}.toml")).exists() && run.join(format!("{d}.proc")).exists()
    });
    let agent = rig.pid("agent.pid");
    let mut second = rig.host_gives_up("mbp");
    let (code, out) = wait_out(&mut second, Duration::from_secs(10));
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("HOST_NAME_TAKEN"), "{out}");
    // 第二个 host 没上线，也没有当成「上一次留下的」去结束第一个 host 的 agent
    assert!(!out.contains("已上线") && !out.contains("结束上一次留下的 agent"), "{out}");
    let files = run.join(format!("{d}.toml")).exists() && run.join(format!("{d}.proc")).exists();
    if !files || !running(agent) {
        // 偶发过一次、没能复现（default/main#743）：再出现时把两边的输出、卡片、派发日志都带上，看清是谁、为什么结束了这次派发
        let alive = running(agent);
        let card = rig.show(1);
        let (c1, o1) = stop(host);
        let log = std::fs::read_to_string(log_file(&rig.s.home, d)).unwrap_or_default();
        panic!(
            "第二个 host 退出后，正在跑的派发 #{d} 不完整了：配置和进程文件在 {files}，agent 还在跑 {alive}\n\
             --- 第二个 host ---\n{out}\n--- 第一个 host（退出码 {c1}）---\n{o1}\n--- 卡片 ---\n{card}\n\
             --- 服务端的派发记录 ---\n{}\n--- agent 日志 ---\n{log}",
            rig.dispatch_log(d).join("\n")
        );
    }
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert!(ended(&rig.show(1), "已停止"));
}

/// agent 主进程退出后，同一进程组里剩下的（忽略 SIGTERM 的）子进程也被结束
#[test]
fn agent_exit_ends_its_process_group() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let host = rig.host("mbp");
    rig.online("mbp");
    rig.mode("orphan");
    assert_eq!(rig.board(&["dispatch", "1", "--host", "mbp"]).code, 0);
    let child = rig.pid("child.pid");
    wait_until("#1 的派发结束", Duration::from_secs(15), || {
        activity(&rig.show(1)).iter().any(|t| t.starts_with("派发结束"))
    });
    wait_until("留下的子进程被结束", Duration::from_secs(20), || !running(child));
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}

/// 卡片 #251：board host 退出时结束的不只是 agent 主进程，它起的子进程（同一进程组）也要结束。
/// 和 `agent_exit_ends_its_process_group` 一起守住 `finish_run()` 里 `kill_rest()` 那一行
#[test]
fn host_exit_ends_the_whole_agent_process_group() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let host = rig.host("mbp");
    rig.online("mbp");
    rig.mode("grandchild");
    assert_eq!(rig.board(&["dispatch", "1", "--host", "mbp"]).code, 0);
    let agent = rig.pid("agent.pid");
    let child = rig.pid("child.pid");
    assert!(running(agent) && running(child));
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    wait_until("agent 和它的子进程都被结束", Duration::from_secs(15), || !running(agent) && !running(child));
    assert!(ended(&rig.show(1), "已停止"), "{:?}", activity(&rig.show(1)));
}

/// 桌面端「设置 → 本机」保存（改配置文件的 [host]，再往 board host 的标准输入写一行 reload）：board host 不重启，
/// 换上新的机器名、白板与目录。不通知就不重新读配置。在跑的 agent 不被停止，接着由同一台机器（改名后的记录）续心跳；
/// 机器列表里始终只有一台
#[test]
fn host_follows_config_without_restart() {
    let rig = Rig::new();
    for t in ["一", "二"] {
        assert_eq!(rig.board(&["new", t]).code, 0);
    }
    let cfg = rig.s.home.join(".board").join("config.toml");
    let base = std::fs::read_to_string(&cfg).unwrap();
    // 白板目录是所在项目的 `<工作空间>/<项目>`，工作空间是它的上一级；`repo` 已经摆到 `<工作空间>/default`
    let repo = rig.ws_ready();
    let host_conf = |name: &str, dir: &Path| {
        let ws = dir.parent().unwrap_or(dir);
        format!("{base}\n[host]\nname = \"{name}\"\nworkspace = \"{}\"\n", ws.display())
    };
    std::fs::write(&cfg, host_conf("mbp", &repo)).unwrap();
    // 像桌面端那样运行，不带 --name、--dir：都跟着配置文件
    let mut host = rig.host_desktop();
    let mut stdin = host.stdin.take().unwrap();
    let mut reload = || {
        use std::io::Write;
        stdin.write_all(b"reload\n").unwrap();
        stdin.flush().unwrap();
    };
    wait_until("mbp 上线", Duration::from_secs(20), || {
        rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true))
    });
    let id = rig.workspace()["hosts"][0]["id"].clone();
    // 一个 agent 在跑
    rig.mode("sleep");
    assert_eq!(rig.board(&["dispatch", "1", "--host", "mbp"]).code, 0);
    wait_until("#1 开始", Duration::from_secs(20), || rig.show(1)["holder"] == "mbp/opus-5.5");
    let pidfile = rig.fake.parent().unwrap().join("agent.pid");
    wait_until("agent 写出进程号", Duration::from_secs(20), || std::fs::read_to_string(&pidfile).is_ok_and(|s| !s.trim().is_empty()));
    let pid = std::fs::read_to_string(&pidfile).unwrap();

    // 桌面端保存：先在服务端改名（board host rename），再写配置文件；目录也换一个
    let other = rig.repo.with_file_name("ws2").join("default");
    std::fs::create_dir_all(&other).unwrap();
    let mut env = rig.s.env();
    env.retain(|(k, _)| *k != "BOARD_AS" && *k != "BOARD");
    let r = rig.s.raw(&env, &["host", "rename", "win", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    std::fs::write(&cfg, host_conf("win", &other)).unwrap();
    // 没有通知：不去读配置，目录还是原来的
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(rig.workspace()["hosts"][0]["dirs"][0]["path"], repo.display().to_string());
    reload();
    wait_until("board host 换上新目录", Duration::from_secs(20), || {
        let ws = rig.workspace();
        let hs = ws["hosts"].as_array().unwrap();
        hs.len() == 1 && hs[0]["name"] == "win" && hs[0]["dirs"][0]["path"] == other.display().to_string()
    });
    // 再过几次上报：还是一台机器（同一条记录），agent 没被停止，卡片仍由它持有
    std::thread::sleep(Duration::from_secs(2));
    let ws = rig.workspace();
    let hs = ws["hosts"].as_array().unwrap();
    assert_eq!(hs.len(), 1, "{hs:?}");
    assert_eq!((hs[0]["id"].clone(), hs[0]["online"].clone()), (id, Value::Bool(true)));
    assert_eq!(rig.show(1)["holder"], "mbp/opus-5.5");
    assert!(Command::new("kill").args(["-0", pid.trim()]).status().unwrap().success(), "在跑的 agent 没有被停止");
    let home = rig.s.home.join(".board").join("host");
    assert!(home.join("win.pid").exists() && !home.join("mbp.pid").exists(), "pid 文件换成新名字");

    // 新派发用新名字、新目录
    let r = rig.board(&["dispatch", "1", "--cancel"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    wait_until("#1 已停止", Duration::from_secs(15), || ended(&rig.show(1), "已停止"));
    rig.mode("review");
    let r = rig.board(&["dispatch", "2", "--host", "win", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let d2 = r.json()["id"].as_i64().unwrap();
    wait_until("#2 交审", Duration::from_secs(15), || ended(&rig.show(2), "已交审"));
    let local = std::fs::read_to_string(log_file(&rig.s.home, d2)).unwrap();
    assert!(local.contains("as: win/opus-5.5 host: win"), "{local}");

    // 工作空间不存在不算配置不对（#185）：照样换上，白板目录按新的工作空间派生，不会报成可用（界面上可以克隆）
    let nope = rig.repo.with_file_name("nope").join("default");
    std::fs::write(&cfg, host_conf("win", &nope)).unwrap();
    reload();
    wait_until("board host 换上不存在的工作空间", Duration::from_secs(20), || {
        let d = rig.workspace()["hosts"][0]["dirs"][0].clone();
        d["path"] == nope.display().to_string() && d["status"] != "ok"
    });

    // 配置不对（没写成 <项目> 或 <项目>/<白板>）：打印一行，接着用原来的
    std::fs::write(&cfg, format!("{base}\n[host]\nname = \"win\"\n\n[host.dirs]\n\"No Pe\" = \"{}\"\n", other.display())).unwrap();
    reload();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(rig.workspace()["hosts"][0]["dirs"][0]["path"], nope.display().to_string());

    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("机器名已改为 win"), "{out}");
    assert!(out.contains("工作空间没有更新：要写成 <项目> 或 <项目>/<白板>：No Pe"), "{out}");
}

/// 远程管理（PRD §9.1）：界面上请求「重新检查」，board host 重新找 agent（新配的 agent 出现）；
/// 「重启 board host」后原地换成新进程（进程号不变）、重新上线
#[test]
fn remote_recheck_and_restart() {
    let rig = Rig::new();
    let mut host = rig.host("mbp");
    let online = |rig: &Rig| rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true));
    wait_until("mbp 上线", Duration::from_secs(20), || online(&rig));
    let ask = |kind: &str| {
        let mut store = board_core::Store::open(&rig.s.db).unwrap();
        store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.host_ask("mbp", kind, false, "octocat")).unwrap()
    };
    let has_agent = |rig: &Rig, id: &str| rig.workspace()["hosts"][0]["agents"].as_array().unwrap().iter().any(|a| a["id"] == id && a["found"] == true);
    assert!(!has_agent(&rig, "newbie"));
    // 在这台机器上配一个新的 agent，再从界面请求重新检查：10 秒内出现，带版本号
    let conf = rig.s.home.join(".board").join("config.toml");
    let mut text = std::fs::read_to_string(&conf).unwrap();
    text += &format!("\n[agents.newbie]\nname = \"Newbie\"\ncmd = [\"{}\"]\n", rig.fake.display());
    std::fs::write(&conf, text).unwrap();
    ask("recheck");
    wait_until("新 agent 出现", Duration::from_secs(20), || has_agent(&rig, "newbie"));
    let h = rig.workspace()["hosts"][0].clone();
    assert!(h["ask"].is_null(), "{h}");
    assert!(h["recheckedAt"].is_i64(), "{h}");
    // 配置文件里新加的 agent 上报时带 custom（服务端据此不把同名的当成已经移除的内置 agent 丢掉，#484）；内置的不带
    let agents = h["agents"].as_array().unwrap();
    assert!(agents.iter().any(|a| a["id"] == "newbie" && a["custom"] == true), "{h}");
    assert!(agents.iter().filter(|a| a["id"] != "newbie").all(|a| a.get("custom").is_none()), "{h}");
    // 重启：先离线（final），再以新进程上线；进程号不变（原地换进程）。新进程的标识写在 pid 文件里：
    // 看它换了（离线到上线可能快得轮询看不到）
    let pid = host.id();
    let pidfile = rig.s.home.join(".board").join("host").join("mbp.pid");
    let instance = |p: &Path| std::fs::read_to_string(p).ok().and_then(|s| s.split_whitespace().nth(2).map(str::to_string));
    let before = instance(&pidfile).expect("pid 文件");
    ask("restart");
    wait_until("重启成新进程", Duration::from_secs(20), || instance(&pidfile).is_some_and(|i| i != before));
    wait_until("重启后上线", Duration::from_secs(20), || online(&rig));
    assert!(host.try_wait().unwrap().is_none(), "还是同一个进程 {pid}");
    let ops: Vec<String> = rig.workspace()["hosts"][0]["ops"].as_array().unwrap().iter().map(|o| o["text"].as_str().unwrap().to_string()).collect();
    assert!(ops.iter().any(|t| t == "正在重启 board host"), "{ops:?}");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("重新检查完了") && out.contains("请求重启 board host") && out.contains("重新启动 board host"), "{out}");
}

/// 从机器导入 skills 按需重扫：host 启动后新加的 skill 不重启也能看到，删掉的重扫后消失（default/main#588）
#[test]
fn remote_skills_rescan_sees_new_and_deleted_skills() {
    let rig = Rig::new();
    let home = rig.s.home.clone();
    let host = rig.host("mbp");
    wait_until("mbp 上线", Duration::from_secs(20), || rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true)));
    wait_until("启动时上报本机 skill 清单", Duration::from_secs(20), || {
        rig.workspace()["hosts"][0]["skillImport"]["able"].as_bool() == Some(true) && rig.workspace()["hosts"][0]["skillImport"]["rescan"].as_bool() == Some(true)
    });
    let has = |name: &str| {
        rig.workspace()["hosts"][0]["skillImport"]["local"]
            .as_array()
            .is_some_and(|xs| xs.iter().any(|x| x["name"] == name))
    };
    let ask = || {
        let mut store = board_core::Store::open(&rig.s.db).unwrap();
        store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.host_ask("mbp", "rescan-skills", false, "octocat")).unwrap();
    };
    let skill = home.join(".claude").join("skills").join("freshone");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(skill.join("SKILL.md"), "# freshone\n").unwrap();
    assert!(!has("freshone"));
    ask();
    wait_until("重扫看到新加的 skill", Duration::from_secs(20), || has("freshone"));
    std::fs::remove_dir_all(&skill).unwrap();
    // 测试里不等服务端的 10 秒防抖
    let store = board_core::Store::open(&rig.s.db).unwrap();
    store
        .conn()
        .execute("UPDATE hosts SET skill_import = json_set(skill_import, '$.rescannedAt', ?1) WHERE name = 'mbp'", rusqlite::params![board_core::now_ms() - 20_000])
        .unwrap();
    ask();
    wait_until("重扫后删掉的 skill 消失", Duration::from_secs(20), || !has("freshone"));
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("重扫完了本机的 skills"), "{out}");
}

/// 同步配置不碰 agent 的模型（#576）：Claude Code 自己的配置文件里有什么（人配的，或以前写进去的）就原样留着，
/// board host 只读回模型和强度上报；派发时不再传 --model / --effort（ACP 入口不带参数，提示词走 session/prompt），
/// 名字第二段和「派发开始」里的模型是配置文件里的
#[test]
fn config_sync_leaves_the_agent_config_and_dispatch_uses_its_model() {
    let rig = Rig::new();
    let printer = rig.fake.parent().unwrap().join("printer.sh");
    // 打印参数，再照常讲 ACP（交给假 agent）
    std::fs::write(&printer, format!("#!/bin/sh\necho \"args: $*\"\nexec \"{}\" \"$@\"\n", rig.fake.display())).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&printer, std::fs::Permissions::from_mode(0o755)).unwrap();
    let conf = rig.s.home.join(".board").join("config.toml");
    let text = std::fs::read_to_string(&conf).unwrap().replace(&rig.fake.display().to_string(), &printer.display().to_string());
    std::fs::write(&conf, text).unwrap();
    // 人自己配的（或以前 board host 写进去的）Claude Code 配置
    let settings = rig.s.home.join(".claude").join("settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let before = "{\n  \"model\": \"m2\",\n  \"env\": {\"ANTHROPIC_BASE_URL\": \"https://relay.example.com\", \"CLAUDE_CODE_EFFORT_LEVEL\": \"high\"}\n}\n";
    std::fs::write(&settings, before).unwrap();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let host = rig.host("mbp");
    wait_until("mbp 上线", Duration::from_secs(20), || {
        rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true))
    });
    // 启动时同步一次：上报了结果，读回配置文件里的模型和强度
    wait_until("启动时同步一次、上报模型", Duration::from_secs(15), || {
        let h = rig.workspace()["hosts"][0].clone();
        !h["sync"]["last"].is_null() && h["agents"].as_array().unwrap().iter().any(|a| a["id"] == "claude" && a["model"] == "m2" && a["effort"] == "high")
    });
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), before, "配置文件原样不动");
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let d = r.json()["id"].as_i64().unwrap();
    let log = log_file(&rig.s.home, d);
    // 等到后面要断言的内容都写进日志：只等 args: 时，CI 上读日志那一刻假 agent 可能只收到了 initialize（default/main#556）
    wait_until("假 agent 打印参数、收到提示词", Duration::from_secs(20), || {
        std::fs::read_to_string(&log).is_ok_and(|s| s.contains("args:") && s.contains("\"method\":\"session/prompt\"") && s.contains("/board-skills 开始执行"))
    });
    let out = std::fs::read_to_string(&log).unwrap();
    assert!(out.lines().any(|l| l.trim_end() == "args:"), "ACP 入口不带参数：{out}");
    assert!(out.contains("\"method\":\"session/prompt\"") && out.contains("/board-skills 开始执行") && !out.contains("--model"), "提示词走 session/prompt，不传模型、强度：{out}");
    let acts = activity(&rig.show(1));
    assert!(acts.iter().any(|t| t.contains("以 mbp/m2-high 领取") && t.contains("模型 m2，强度 high")), "{acts:?}");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), before, "派发也不碰配置文件");
}

/// 按角色派发：board host 给这一个进程换上角色的供应商（ACP providers/set，key 在请求头里，日志里遮住），
/// 模型、强度按角色写进派发记录和名字，附加说明接在提示词后面；agent 自己的配置文件不碰
#[test]
fn role_dispatch_switches_the_provider_for_this_process_only() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let host = rig.host("mbp");
    wait_until("mbp 上线", Duration::from_secs(20), || {
        rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true))
    });
    {
        let mut store = board_core::Store::open(&rig.s.db).unwrap();
        let now = board_core::now_ms();
        let p = board_core::providers::Provider {
            name: "relay".into(),
            endpoints: vec![board_core::providers::ProviderEndpoint { interface: "anthropic".into(), url: "https://relay.example.com/v1".into() }],
            api_key: Some("sk-test-role".into()),
            models: vec!["m1".into(), "m2".into()],
            ..Default::default()
        };
        store.write(now, board_core::Origin::ui(None), |w| w.provider_put(p, "buglan", "")).unwrap();
        let role = board_core::profiles::Profile {
            name: "修复".into(),
            agent: "claude".into(),
            provider: "relay".into(),
            model: "m2".into(),
            effort: "high".into(),
            note: "先写能复现的测试".into(),
            ..Default::default()
        };
        store.write(now, board_core::Origin::ui(None), |w| w.profile_put(&role, "buglan")).unwrap();
    }
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--profile", "修复", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let d = r.json()["id"].as_i64().unwrap();
    let log = log_file(&rig.s.home, d);
    wait_until("假 agent 收到提示词", Duration::from_secs(20), || {
        std::fs::read_to_string(&log).is_ok_and(|s| s.contains("\"method\":\"session/prompt\""))
    });
    let out = std::fs::read_to_string(&log).unwrap();
    let set = out.find("\"method\":\"providers/set\"").expect("先换供应商");
    let new = out.find("\"method\":\"session/new\"").expect("再开会话");
    assert!(set < new, "{out}");
    assert!(out.contains("\"Authorization\":\"***\"") && !out.contains("sk-test-role"), "日志里的 key 遮住：{out}");
    assert!(out.contains("先写能复现的测试"), "附加说明接在提示词后面：{out}");
    let url = std::fs::read_to_string(rig.fake.parent().unwrap().join("provider-url")).unwrap();
    assert_eq!(url.trim(), "https://relay.example.com", "Anthropic 的地址不带 /v1");
    let settings = std::fs::read_to_string(rig.s.home.join(".claude").join("settings.json")).unwrap_or_default();
    assert!(!settings.contains("relay") && !settings.contains("\"m2\""), "agent 自己的配置文件不碰：{settings}");
    let acts = activity(&rig.show(1));
    assert!(acts.iter().any(|t| t.contains("修复（Claude Code · relay · m2 · high）")), "{acts:?}");
    assert!(acts.iter().any(|t| t.contains("以 mbp/m2-high 领取") && t.contains("模型 m2，强度 high")), "{acts:?}");
    // 这次的供应商文件用完就删
    let left: Vec<_> = std::fs::read_dir(rig.s.home.join(".board")).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".provider.json")).collect();
    assert!(left.is_empty());
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("sk-test-role"), "输出里没有 key：{out}");
}

/* ------------------------------ 兜底：单次最长运行、没输出多久算卡住 ------------------------------ */

impl Rig {
    /// 在界面上改这台机器的一项设置（走服务端，和界面一样）
    fn set_host(&self, name: &str, patch: serde_json::Value) {
        let mut store = board_core::Store::open(&self.s.db).unwrap();
        let p: board_core::HostPatch = serde_json::from_value(patch).unwrap();
        store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.host_update(name, &p)).unwrap();
    }

    /// 在这块白板上加一个错误节点（「搁置」，从 doing 连过去），超时的卡片移到这里；返回它的标识
    fn add_error_status(&self) -> String {
        let mut store = board_core::Store::open(&self.s.db).unwrap();
        let now = board_core::now_ms();
        let st = store
            .write(now, board_core::Origin::ui(None), |w| w.create_status("default/main", "搁置", None))
            .unwrap();
        store
            .write(now, board_core::Origin::ui(None), |w| {
                w.update_edges("default/main", &[(String::from("doing"), st.key.clone())], &[])
            })
            .unwrap();
        store
            .write(now, board_core::Origin::ui(None), |w| {
                w.update_status("default/main", &st.key, board_core::StatusPatch { err: Some(true), ..Default::default() })
            })
            .unwrap();
        st.key
    }
}

/// #198 验收 1：单次最长运行到时间后，进程树按「人停止」的流程被结束，结果「超时」，
/// 卡片移到错误节点，评论写明原因和日志最后 20 行
#[test]
fn max_run_stops_agent_and_records_timeout() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let error = rig.add_error_status();
    rig.minute_ms_short();
    let host = rig.host("mbp");
    rig.online("mbp");
    rig.mode("sleep");
    let d = rig.dispatch_running(1);
    let agent = rig.pid("agent.pid");
    assert!(running(agent));
    // agent 已经在跑（默认 3 小时）时，界面上把单次最长运行改成 30 分钟、关掉「没输出多久算卡住」（假 agent 输出一行后就睡，
    // 不然默认的 20 分钟先到）：不重启 board host，在跑的这个也按新值算（#198 验收 3）
    rig.set_host("mbp", serde_json::json!({ "maxRun": 30, "idleRun": 0 }));
    // 30 分钟 × 0.2 秒/分钟：到时间后 host 自己结束它
    wait_until("#1 超时", Duration::from_secs(45), || ended(&rig.show(1), "超时"));
    let c = rig.show(1);
    assert_eq!(c["column"], error, "超时按异常退出的规则移到错误节点");
    let texts = activity(&c);
    assert!(texts.iter().any(|t| t.contains("运行超过 30 分钟，board host 停止了它")), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("sleeping")), "评论里附上日志最后几行：{texts:?}");
    assert!(!running(agent), "进程树要被结束");
    // 派发记录的结果
    let store = board_core::Store::open(&rig.s.db).unwrap();
    let d1 = store.read(|r| r.dispatch(d)).unwrap();
    assert_eq!(d1.result.as_deref(), Some("timeout"));
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}

/// #198 验收 2：输出过内容后长时间没有输出的假 agent 到时间被停止；一行都没输出过的（Claude Code -p）不受影响
#[test]
fn idle_run_stops_agents_that_go_quiet() {
    let rig = Rig::new();
    for t in ["一", "二"] {
        assert_eq!(rig.board(&["new", t]).code, 0);
    }
    rig.minute_ms_short();
    let host = rig.host("mbp");
    rig.online("mbp");
    // 最多 2 个会话；没输出 5 分钟算卡住；单次最长运行不限。
    // 用直接启动：登录 shell 自己会往标准错误里写几行（「no job control…」），那样就没有「一行都没输出」的派发了
    rig.set_host("mbp", serde_json::json!({ "max": 2, "idleRun": 5, "maxRun": 0, "env": { "agent": "claude", "env": "direct" } }));
    // 一：输出一行后再也不输出 → 该被停止
    rig.mode("chatty");
    rig.dispatch_running(1);
    let chatty = rig.pid("agent.pid");
    wait_until("#1 超时", Duration::from_secs(40), || ended(&rig.show(1), "超时"));
    assert!(activity(&rig.show(1)).iter().any(|t| t.contains("5 分钟没有任何输出，board host 停止了它")));
    assert!(!running(chatty));
    // 二：握手之后一句都不说 → 也算（日志里有 board acp 写的握手），一样被停止
    std::fs::remove_file(rig.fake.parent().unwrap().join("agent.pid")).unwrap();
    rig.mode("quiet");
    assert_eq!(rig.board(&["dispatch", "2", "--host", "mbp"]).code, 0);
    wait_until("#2 开始", Duration::from_secs(15), || rig.show(2)["holder"] == "mbp/opus-5.5");
    let quiet = rig.pid("agent.pid");
    wait_until("#2 超时", Duration::from_secs(40), || ended(&rig.show(2), "超时"));
    assert!(!running(quiet));
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}

/// #803：agent 在 board wait 里等留言时没有输出，等得比「没输出多久算卡住」久也不算卡住；
/// wait 被杀掉、之后真的卡住了，照样到时间停止。普通派发（#1）和加入协作（#2，持有者是别人）都一样
#[test]
fn board_wait_is_not_a_hang() {
    let rig = Rig::new();
    for t in ["一", "二"] {
        assert_eq!(rig.board(&["new", t]).code, 0);
    }
    rig.minute_ms_short();
    rig.ws_ready();
    let ws = format!("--workspace={}", rig.ws().display());
    let host = rig.spawn_host_env(&["host", "--name", "mbp", &ws], false, &[("BOARD_HEARTBEAT_INTERVAL", "0.2")]);
    rig.online("mbp");
    // 没输出 10 分钟（2 秒）算卡住；第一次 wait 等 6 秒，第二次一直等
    rig.set_host("mbp", serde_json::json!({ "max": 2, "idleRun": 10, "maxRun": 0 }));
    rig.mode("wait");
    let work = rig.dispatch_running(1);
    assert_eq!(rig.board(&["claim", "2"]).code, 0);
    let r = rig.board(&["dispatch", "2", "--host", "mbp", "--agent", "claude", "--join", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let join = r.json()["id"].as_i64().unwrap();
    let result = |id: i64| board_core::Store::open(&rig.s.db).unwrap().read(|r| r.dispatch(id)).unwrap().result;

    let file = |name: &str| rig.fake.with_file_name(name);
    let run = rig.s.home.join(".board").join("host").join("run").join("mbp");
    for (card, id, holder) in [(1, work, "mbp/opus-5.5"), (2, join, "test/maker")] {
        let waited = file(&format!("waited.{card}"));
        wait_until(&format!("#{card} 第一次 wait 等到超时"), Duration::from_secs(40), || waited.exists());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&waited).unwrap()).unwrap();
        assert_eq!((&v["timeout"], &v["holder"], &v["warning"]), (&true.into(), &holder.into(), &Value::Null), "{v}");
        // 第二次更新标记（0.2 秒一次）15 次以上：没输出已经超过 2 秒，还在跑
        let mark = run.join(format!("{id}.wait"));
        wait_until(&format!("#{card} 第二次 wait 一直在更新标记"), Duration::from_secs(20), || {
            waited.metadata().unwrap().modified().unwrap().elapsed().unwrap() > Duration::from_secs(3)
                && std::fs::read_to_string(&mark).is_ok_and(|s| s.trim().split(' ').nth(1).and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n >= 15))
        });
        assert_eq!(result(id), None, "#{card} 还在跑");
    }
    // 杀掉 wait，agent 从此不动
    std::fs::write(file("go"), "").unwrap();
    for (card, id) in [(1, work), (2, join)] {
        wait_until(&format!("#{card} 超时"), Duration::from_secs(40), || result(id).as_deref() == Some("timeout"));
        assert!(activity(&rig.show(card)).iter().any(|t| t.contains("10 分钟没有任何输出")), "{:?}", activity(&rig.show(card)));
        assert!(!running(rig.pid(&format!("agent.pid{card}"))));
        assert!(!run.join(format!("{id}.wait")).exists(), "结束后删掉标记");
    }
    assert_eq!(rig.show(2)["holder"], "test/maker", "停掉协作者不影响持有者");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}

impl Rig {
    /// 兜底相关的测试：一分钟缩成 0.2 秒（30 分钟 = 6 秒），等超时不用等太久（必须在启动 board host 之前写）
    fn minute_ms_short(&self) {
        std::fs::write(self.fake.parent().unwrap().join("minute-ms"), "200").unwrap();
    }
}

/// #198 验收 4：两台机器都在跑时点「全部停止」：确认后（界面上）两边的派发都在 10 秒内结束，
/// 两台机器都变成暂停；「全部恢复」后恢复接单。排队的派发继续排队
#[test]
fn pause_all_and_stop_all_from_ui() {
    let rig = Rig::new();
    for t in ["一", "二"] {
        assert_eq!(rig.board(&["new", t]).code, 0);
    }
    let a = rig.host("mbp");
    rig.online("mbp");
    // 两台机器共用一个令牌（升级前那样）：mbp 已经绑着它照常上报，再把它绑到 desk 让 desk 登记（#507）
    rig.bind("desk");
    let b = rig.host("desk");
    rig.online("desk");
    rig.mode("sleep");
    assert_eq!(rig.board(&["dispatch", "1", "--host", "mbp"]).code, 0);
    assert_eq!(rig.board(&["dispatch", "2", "--host", "desk"]).code, 0);
    wait_until("#1 开始", Duration::from_secs(15), || rig.show(1)["holder"] == "mbp/opus-5.5");
    wait_until("#2 开始", Duration::from_secs(15), || rig.show(2)["holder"] == "desk/opus-5.5");

    // 全部暂停：两台都暂停接单，在跑的不受影响
    let hosts = rig.ui_post("/api/hosts/pause-all", serde_json::json!({ "paused": true }));
    assert!(hosts.as_array().is_some_and(|h| h.iter().all(|x| x["paused"] == true)), "{hosts}");
    assert_eq!(rig.workspace()["dispatches"][0]["state"], "running");

    // 全部恢复
    let hosts = rig.ui_post("/api/hosts/pause-all", serde_json::json!({ "paused": false }));
    assert!(hosts.as_array().is_some_and(|h| h.iter().all(|x| x["paused"] == false)), "{hosts}");

    // 全部停止：两边的派发 10 秒内结束，两台都暂停
    let hosts = rig.ui_post("/api/hosts/stop-all", serde_json::json!({}));
    assert!(hosts.as_array().is_some_and(|h| h.iter().all(|x| x["paused"] == true)), "{hosts}");
    wait_until("#1 已停止", Duration::from_secs(20), || ended(&rig.show(1), "已停止"));
    wait_until("#2 已停止", Duration::from_secs(20), || ended(&rig.show(2), "已停止"));
    let texts = activity(&rig.show(1));
    assert!(texts.iter().any(|t| t.contains("buglan 停止了这次派发")), "停止评论写是谁停的：{texts:?}");
    let ws = rig.workspace();
    assert!(ws["hosts"].as_array().unwrap().iter().all(|h| h["paused"] == true));

    // 暂停时新的派发排队
    assert_eq!(rig.board(&["new", "三"]).code, 0);
    assert_eq!(rig.board(&["dispatch", "3", "--host", "mbp"]).code, 0);
    std::thread::sleep(Duration::from_secs(2));
    assert!(rig.show(3)["holder"].is_null(), "全部停止之后暂停接单，新的派发排队");

    // 恢复接单后，排队的接着开始
    rig.ui_post("/api/hosts/pause-all", serde_json::json!({ "paused": false }));
    wait_until("#3 开始", Duration::from_secs(15), || rig.show(3)["holder"] == "mbp/opus-5.5");

    let (code, out) = stop(a);
    assert_eq!(code, 0, "{out}");
    let (code, out) = stop(b);
    assert_eq!(code, 0, "{out}");
}

/* ------------------------------ 自检（PRD §10.12「自检」） ------------------------------ */

/// #191：界面上请求自检，board host 在后台用假 agent 问一句、对白板目录做 git fetch 和 push --dry-run，回报结果；
/// 假 agent 说没登录、origin 指向不存在的地址时对应的项失败并写明原因，远端不会出现 board-selftest 分支
#[test]
fn selftest_checks_agent_git_and_version() {
    let rig = Rig::new();
    let root = rig.repo.parent().unwrap().to_path_buf();
    let sh = |script: &str| {
        let out = common::isolate_git(Command::new("sh").arg("-c").arg(script).current_dir(&root)).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    // 远端写绝对路径：rig.host 会把 repo 搬进工作空间（`<工作空间>/default/main`），相对路径 ../origin.git 就指错了
    sh(&format!(
        "git init -q --bare origin.git && cd repo && git init -q && git -c user.email=t@t -c user.name=t commit -q --allow-empty -m init && git remote add origin '{}' && git push -q origin HEAD:refs/heads/main",
        root.join("origin.git").display()
    ));
    rig.mode("review");
    let host = rig.host("mbp");
    let online = |rig: &Rig| rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true));
    wait_until("mbp 上线", Duration::from_secs(20), || online(&rig));
    let ask = |agent: Option<&str>| {
        let mut store = board_core::Store::open(&rig.s.db).unwrap();
        store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.host_selftest("mbp", agent, "octocat")).unwrap()
    };
    let done = |rig: &Rig| {
        let h = rig.workspace()["hosts"][0].clone();
        (h["selftest"]["asks"].is_null() && h["selftest"]["items"].as_array().is_some_and(|i| !i.is_empty())).then_some(h)
    };
    let item = |h: &Value, kind: &str| h["selftest"]["items"].as_array().unwrap().iter().find(|i| i["kind"] == kind).cloned().unwrap_or(Value::Null);
    ask(None);
    let begun = Instant::now();
    while done(&rig).is_none() && begun.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(200));
    }
    let Some(h) = done(&rig) else {
        let ws = rig.workspace();
        let (_, out) = stop(host);
        panic!("自检没做完：{}\n{out}", ws["hosts"][0]["selftest"]);
    };
    assert_eq!(item(&h, "agent")["key"], "claude", "{h}");
    assert_eq!(item(&h, "agent")["ok"], true, "{h}");
    assert_eq!(item(&h, "git")["ok"], true, "{h}");
    assert_eq!(item(&h, "version")["ok"], true, "{h}");
    assert!(item(&h, "agent")["at"].as_i64().unwrap() > 0);
    let agents: Vec<&Value> = h["selftest"]["items"].as_array().unwrap().iter().filter(|i| i["kind"] == "agent").collect();
    assert_eq!(agents.len(), 1, "找不到命令的 dsh、codex 不查：{h}");

    // 没登录、origin 指向不存在的地址
    rig.mode("nologin");
    // repo 已经被 rig.host 搬进工作空间
    sh(&format!("git -C '{}' remote set-url origin /nope/missing.git", rig.ws_ready().display()));
    ask(None);
    wait_until("第二次自检做完", Duration::from_secs(30), || done(&rig).is_some_and(|h| item(&h, "agent")["ok"] == false));
    let h = done(&rig).unwrap();
    assert!(item(&h, "agent")["why"].as_str().unwrap().starts_with("没有登录：Not logged in"), "{h}");
    let git = item(&h, "git");
    assert_eq!(git["ok"], false, "{h}");
    assert!(git["why"].as_str().unwrap().contains("远端仓库不存在"), "{git}");
    let refs = common::git_cmd(&root.join("origin.git")).arg("for-each-ref").output().unwrap();
    assert!(!String::from_utf8_lossy(&refs.stdout).contains("board-selftest"), "dry-run 不会推上去");
    let ops: Vec<String> = h["ops"].as_array().unwrap().iter().map(|o| o["text"].as_str().unwrap().to_string()).collect();
    assert!(ops.iter().any(|t| t.starts_with("自检通过")) && ops.iter().any(|t| t.contains("没通过")), "{ops:?}");

    // 修好 origin 后重新拉取：只查 git，不问 agent（agent 那一项还是上一次的「没登录」）
    sh(&format!("git -C '{}' remote set-url origin '{}'", rig.ws_ready().display(), root.join("origin.git").display()));
    {
        let mut store = board_core::Store::open(&rig.s.db).unwrap();
        store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.host_selftest_git("mbp", "octocat")).unwrap();
    }
    wait_until("重新拉取做完", Duration::from_secs(30), || done(&rig).is_some_and(|h| item(&h, "git")["ok"] == true));
    let h = done(&rig).unwrap();
    assert_eq!(item(&h, "agent")["ok"], false, "重新拉取不重跑 agent：{h}");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("请求自检") && out.contains("自检做完"), "{out}");
    assert!(out.contains("请求重新拉取"), "{out}");
}

/* ------------------------------ 装成服务（#190）：守护进程 ------------------------------ */

/// `board host --service`（`board host --install` 装的服务里运行的就是它）：board host 被 kill -9 后很快重新上线
/// （测试里等 0.5 秒，默认 10 秒），输出写进 ~/.board/host/host.log；停止服务（SIGTERM）时 board host 收尾、机器离线，守护进程退出码 0
#[test]
fn service_restarts_host_after_kill9() {
    let rig = Rig::new();
    rig.mode("review");
    let sup = rig.service("mbp");
    let online = |rig: &Rig| rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true));
    wait_until("mbp 上线", Duration::from_secs(20), || online(&rig));
    let pidfile = rig.s.home.join(".board").join("host").join("mbp.pid");
    let field = |i: usize| std::fs::read_to_string(&pidfile).ok().and_then(|s| s.split_whitespace().nth(i).map(str::to_string));
    let (pid, before) = (field(0).unwrap(), field(2).unwrap());
    assert_ne!(pid.parse::<u32>().unwrap(), sup.id(), "board host 是守护进程的子进程");
    unsafe {
        libc_kill(pid.parse().unwrap(), 9);
    }
    // 10 秒内（这里 0.5 秒）重新启动，以新进程上线（带上一次的标识接回名字）
    wait_until("被 kill -9 后重新上线", Duration::from_secs(15), || field(2).is_some_and(|i| i != before) && online(&rig));
    let log = rig.s.home.join(".board").join("host").join("host.log");
    // board host 拿到心跳响应之后才打印「已上线」，守护进程再把它转写进 host.log：服务端看到上线、pid 文件换了实例标识时，
    // 这一行可能还没落盘，读一次就断言会偶发失败（v0.1.35 的 deploy 就这么挂的）。等它出现，超时和上面等上线一样
    wait_until("host.log 里出现「mbp 已上线」", Duration::from_secs(15), || std::fs::read_to_string(&log).is_ok_and(|t| t.contains("mbp 已上线")));
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("启动 board host（第 1 次") && text.contains("异常退出（被信号 9 结束）") && text.contains("启动 board host（第 2 次"), "{text}");
    // 停止服务：board host 收尾（机器离线），守护进程退出码 0
    let (code, out) = stop(sup);
    assert_eq!(code, 0, "{out}");
    wait_until("mbp 离线", Duration::from_secs(20), || !online(&rig));
    // 「收到停止信号」「守护进程退出」是守护进程自己写的，stop 等到它退出才返回，读的时候已经在日志里
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("收到停止信号") && text.contains("守护进程退出"), "{text}");
    assert!(!rig.s.home.join(".board").join("host").join("service.pid").exists());
}

/* ------------------------------ 守护进程单实例接管（#607） ------------------------------ */

fn host_file(rig: &Rig, f: &str) -> std::path::PathBuf {
    rig.s.home.join(".board").join("host").join(f)
}

fn online(rig: &Rig, name: &str) -> bool {
    rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == name && x["online"] == true))
}

fn service_pid(rig: &Rig) -> Option<u32> {
    std::fs::read_to_string(host_file(rig, "service.pid")).ok().and_then(|s| s.trim().parse().ok())
}

/// 进程还在（僵尸算不在：测试进程还没收尸的子进程）
fn alive(pid: u32) -> bool {
    let out = Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().unwrap();
    let st = String::from_utf8_lossy(&out.stdout);
    out.status.success() && !st.trim().is_empty() && !st.trim().starts_with('Z')
}

/// 连续启动两个同样的 `board host --service`：后启动的让前一个（连同它的 board host）收尾退出，自己成为唯一的守护进程、上线；
/// 不出现 HOST_NAME_TAKEN 重启循环
#[test]
fn service_takes_over_running_service() {
    let rig = Rig::new();
    rig.mode("review");
    let mut old = rig.service("mbp");
    wait_until("旧守护进程上线", Duration::from_secs(20), || online(&rig, "mbp") && service_pid(&rig) == Some(old.id()));
    let old_host = std::fs::read_to_string(host_file(&rig, "mbp.pid")).unwrap().split_whitespace().next().unwrap().parse::<u32>().unwrap();
    let new = rig.service("mbp");
    // 旧的守护进程收尾后正常退出（退出码 0），它启动的 board host 也退出
    let (code, out) = wait_out(&mut old, Duration::from_secs(30));
    assert_eq!(code, 0, "{out}");
    wait_until("旧 board host 退出", Duration::from_secs(10), || !alive(old_host));
    wait_until("新守护进程写 pid、上线", Duration::from_secs(20), || {
        service_pid(&rig) == Some(new.id())
            && online(&rig, "mbp")
            && std::fs::read_to_string(host_file(&rig, "mbp.pid")).is_ok_and(|s| !s.starts_with(&format!("{old_host} ")))
    });
    let log = std::fs::read_to_string(host_file(&rig, "host.log")).unwrap();
    assert!(log.contains(&format!("（进程 {}）：让它收尾退出，由这个接管", old.id())), "{log}");
    assert!(!log.contains("HOST_NAME_TAKEN"), "{log}");
    let (code, out) = stop(new);
    assert_eq!(code, 0, "{out}");
}

/// 旧守护进程已经不在 service.pid 里（脱离 launchd 后被新的覆盖了），pid 文件指向一个无关的进程：
/// 新的守护进程不碰那个无关进程、只清掉 pid 文件，从进程表里找到旧守护进程接管
#[test]
fn service_takes_over_detached_service_without_touching_unrelated_pid() {
    let rig = Rig::new();
    rig.mode("review");
    let mut old = rig.service("mbp");
    wait_until("旧守护进程上线", Duration::from_secs(20), || online(&rig, "mbp") && service_pid(&rig) == Some(old.id()));
    let mut unrelated = Command::new("sleep").arg("60").spawn().unwrap();
    std::fs::write(host_file(&rig, "service.pid"), format!("{}\n", unrelated.id())).unwrap();
    let new = rig.service("mbp");
    let (code, out) = wait_out(&mut old, Duration::from_secs(30));
    assert_eq!(code, 0, "{out}");
    wait_until("新守护进程上线", Duration::from_secs(20), || service_pid(&rig) == Some(new.id()) && online(&rig, "mbp"));
    assert!(unrelated.try_wait().unwrap().is_none(), "无关的进程不能被结束");
    let log = std::fs::read_to_string(host_file(&rig, "host.log")).unwrap();
    assert!(log.contains(&format!("service.pid 记的进程 {} 不是这个服务的守护进程", unrelated.id())), "{log}");
    let _ = unrelated.kill();
    let _ = unrelated.wait();
    let (code, out) = stop(new);
    assert_eq!(code, 0, "{out}");
}

/// service.pid 是已经不在的进程：只清掉，照常启动、上线
#[test]
fn service_starts_with_stale_pid_file() {
    let rig = Rig::new();
    rig.mode("review");
    let mut gone = Command::new("true").spawn().unwrap();
    let pid = gone.id();
    gone.wait().unwrap();
    std::fs::create_dir_all(host_file(&rig, "")).unwrap();
    std::fs::write(host_file(&rig, "service.pid"), format!("{pid}\n")).unwrap();
    let sup = rig.service("mbp");
    wait_until("上线", Duration::from_secs(20), || service_pid(&rig) == Some(sup.id()) && online(&rig, "mbp"));
    let log = std::fs::read_to_string(host_file(&rig, "host.log")).unwrap();
    assert!(log.contains(&format!("service.pid 记的进程 {pid} 已经不在：清掉 pid 文件")), "{log}");
    let (code, out) = stop(sup);
    assert_eq!(code, 0, "{out}");
}

/// 守护进程自己被 kill -9，它启动的 board host 留了下来、还占着名字：新的守护进程认出这个遗留的 board host（由守护进程启动、
/// 父进程已经不是守护进程），让它收尾退出后接管上线
#[test]
fn service_takes_over_orphaned_host() {
    let rig = Rig::new();
    rig.mode("review");
    let mut old = rig.service("mbp");
    wait_until("旧守护进程上线", Duration::from_secs(20), || online(&rig, "mbp") && service_pid(&rig) == Some(old.id()));
    let orphan = std::fs::read_to_string(host_file(&rig, "mbp.pid")).unwrap().split_whitespace().next().unwrap().parse::<u32>().unwrap();
    unsafe {
        libc_kill(old.id() as i32, 9);
    }
    let _ = old.wait();
    let new = rig.service("mbp");
    wait_until("遗留的 board host 退出", Duration::from_secs(30), || !alive(orphan));
    wait_until("新守护进程上线", Duration::from_secs(20), || {
        service_pid(&rig) == Some(new.id())
            && online(&rig, "mbp")
            && std::fs::read_to_string(host_file(&rig, "mbp.pid")).is_ok_and(|s| !s.starts_with(&format!("{orphan} ")))
    });
    let (code, out) = stop(new);
    assert_eq!(code, 0, "{out}");
}

/// 机器名被不是本机守护进程管的 board host 占着（另一台机器、手动开的）：守护进程回收不了，重试一次后记下原因、正常退出，
/// 不再每 10 秒重启刷日志；占着名字的 board host 不受影响
#[test]
fn service_gives_up_when_name_taken_elsewhere() {
    let rig = Rig::new();
    rig.mode("review");
    let other = rig.host("mbp");
    wait_until("手动开的 board host 上线", Duration::from_secs(20), || online(&rig, "mbp"));
    let mut sup = rig.service("mbp");
    let (code, out) = wait_out(&mut sup, Duration::from_secs(30));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("HOST_NAME_TAKEN") && out.contains("不再重启"), "{out}");
    let log = std::fs::read_to_string(host_file(&rig, "host.log")).unwrap();
    assert_eq!(log.matches("启动 board host（第").count(), 2, "只重试一次：{log}");
    assert!(online(&rig, "mbp"));
    let (code, out) = stop(other);
    assert_eq!(code, 0, "{out}");
}

/* ------------------------------ skills 共用库（#186） ------------------------------ */

/// A 上 `board skills push`：在线的 B（这里的 board host）几秒内装进它每个找到的 agent 的 skill 目录，上报「已同步」；
/// 改了再推换成新版本；本机原来就有的同名目录不覆盖；`rm` 之后同步装的那份删掉。
/// 随服务端版本的 board-skills 自动装上，bin/<平台>/board 是 board host 自己的
#[test]
fn skills_push_sync_update_and_remove() {
    let rig = Rig::new();
    let skills = rig.s.home.join(".claude").join("skills");
    // B 上本来就有一个同名的 mine（不是 Board 装的）
    std::fs::create_dir_all(skills.join("mine")).unwrap();
    std::fs::write(skills.join("mine").join("SKILL.md"), "local").unwrap();
    let host = rig.host("mbp");
    let last = |rig: &Rig| rig.workspace()["hosts"][0]["sync"]["last"]["skills"].clone();
    // 新机器 skills 默认「不改」：只装 board-skills
    wait_until("board-skills 自动装上", Duration::from_secs(20), || last(&rig)["state"] == "off");
    let bs = skills.join("board-skills");
    assert!(bs.join("SKILL.md").is_file() && bs.join("scripts").join("board").is_file());
    assert!(bs.join(".board-sync").is_file());
    let plat = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", _) => "darwin-x64",
        ("linux", "aarch64") => "linux-arm64",
        _ => "linux-x64",
    };
    let own = std::fs::metadata(env!("CARGO_BIN_EXE_board")).unwrap().len();
    assert_eq!(std::fs::metadata(bs.join("bin").join(plat).join("board")).unwrap().len(), own, "bin 里是 board host 自己的 board");

    // A 上 push 一个 skill：B 还是「不改」，不装
    let src = rig.repo.parent().unwrap().join("notes");
    std::fs::create_dir_all(src.join("ref")).unwrap();
    std::fs::write(src.join("SKILL.md"), "# notes v1").unwrap();
    std::fs::write(src.join("ref").join("a.md"), "a").unwrap();
    let r = rig.board(&["skills", "push", src.to_str().unwrap(), "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    std::thread::sleep(Duration::from_secs(2));
    assert!(!skills.join("notes").exists(), "「不改」的机器不装库里的");
    // B 改成「用服务器的」：装上
    rig.set_host("mbp", serde_json::json!({ "syncSkills": true }));
    wait_until("B 装上 notes", Duration::from_secs(15), || std::fs::read_to_string(skills.join("notes").join("SKILL.md")).is_ok_and(|t| t == "# notes v1"));
    assert_eq!(std::fs::read_to_string(skills.join("notes").join("ref").join("a.md")).unwrap(), "a");
    wait_until("上报已写入", Duration::from_secs(20), || last(&rig)["state"] == "synced" && last(&rig)["count"] == 2);
    // 同名的本机目录，内容和库里一样（就是从它推的）：算已同步，不动它
    let r = rig.board(&["skills", "push", skills.join("mine").to_str().unwrap()]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    wait_until("mine 一样不用换", Duration::from_secs(20), || last(&rig)["count"] == 3);
    assert!(!skills.join("mine").join(".board-sync").exists(), "本机自己的目录不动");
    // 库里换成别的内容：本机的不是 Board 装的，挪进备份，换成库里的
    let other = rig.repo.parent().unwrap().join("other").join("mine");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("SKILL.md"), "other").unwrap();
    let r = rig.board(&["skills", "push", other.to_str().unwrap()]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    wait_until("mine 换成库里的", Duration::from_secs(20), || std::fs::read_to_string(skills.join("mine").join("SKILL.md")).is_ok_and(|t| t == "other"));
    wait_until("上报替换了 mine", Duration::from_secs(20), || last(&rig)["replaced"] == serde_json::json!(["mine"]));
    let backup = rig.s.home.join(".board").join("host").join("skills-backup");
    let saved: Vec<_> = std::fs::read_dir(&backup).unwrap().flatten().collect();
    assert!(saved.len() == 1 && std::fs::read_to_string(saved[0].path().join("SKILL.md")).unwrap() == "local", "旧的在备份里");
    // 改了再推：更新到新版本
    std::fs::write(src.join("SKILL.md"), "# notes v2").unwrap();
    let r = rig.board(&["skills", "push", src.to_str().unwrap(), "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    wait_until("B 更新 notes", Duration::from_secs(20), || std::fs::read_to_string(skills.join("notes").join("SKILL.md")).is_ok_and(|t| t == "# notes v2"));
    // ls 能看到库和本机状态
    let r = rig.board(&["skills", "ls"]);
    assert!(r.out.contains("board-skills") && r.out.contains("notes") && r.out.contains("已同步"), "{}", r.out);
    // board-skills 不能删；rm notes：B 上同步装的删掉
    assert_ne!(rig.board(&["skills", "rm", "board-skills"]).code, 0);
    let r = rig.board(&["skills", "rm", "notes"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    wait_until("B 删掉 notes", Duration::from_secs(20), || !skills.join("notes").exists());
    assert!(skills.join("mine").join("SKILL.md").is_file());
    // board host 在跑时 sync 交给它
    let r = rig.board(&["skills", "sync"]);
    assert!(r.out.contains("由它来做"), "{}", r.out);
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("skills：装上") && out.contains("notes"), "{out}");
}

/// 选工作空间（机器详情与配置同步重构）：界面问「列目录」，服务端转给这台机器的 board host，它列出子文件夹回传——
/// 只有文件夹、标出 git 仓库和下面有几个仓库，chain 从最上面一层（用户目录）展开到它
#[test]
fn list_dir_goes_through_the_real_board_host() {
    let rig = Rig::new();
    let base = rig.s.home.join("code");
    for x in ["board/.git", "notes/.git", "wt/one/.git", "plain"] {
        std::fs::create_dir_all(base.join(x)).unwrap();
    }
    std::fs::write(base.join("README.md"), "x").unwrap();
    let host = rig.host("mbp");
    rig.online("mbp");
    let out = rig.ui_post("/api/hosts/mbp/ls", serde_json::json!({ "path": "~/code" }));
    let names: Vec<(String, bool, i64)> = out["entries"].as_array().unwrap().iter().map(|e| (e["name"].as_str().unwrap().to_string(), e["git"] == true, e["repos"].as_i64().unwrap())).collect();
    assert_eq!(names, vec![("board".into(), true, 0), ("notes".into(), true, 0), ("plain".into(), false, 0), ("wt".into(), false, 1)], "{out}");
    let home = rig.s.home.canonicalize().unwrap_or(rig.s.home.clone()).display().to_string();
    let chain: Vec<String> = out["chain"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    assert_eq!(chain.first().map(String::as_str), Some(""), "{out}");
    assert!(chain.last().unwrap().ends_with("/code") && chain.len() == 3, "{chain:?}（home {home}）");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}

/// 超过 5 MB 的 skill 被拒绝，并说明原因（命令行先拦，服务端也拦）
#[test]
fn skills_push_rejects_big_skill() {
    let rig = Rig::new();
    let big = rig.repo.parent().unwrap().join("big");
    std::fs::create_dir_all(&big).unwrap();
    std::fs::write(big.join("SKILL.md"), "x").unwrap();
    std::fs::write(big.join("blob.bin"), vec![0u8; 5 * 1024 * 1024 + 1]).unwrap();
    let r = rig.board(&["skills", "push", big.to_str().unwrap()]);
    assert_ne!(r.code, 0);
    assert!(r.err.contains("超过 5 MB"), "{}", r.err);
    // 绕过命令行直接调接口：服务端同样拒绝
    let data = board_core::skills::b64(&vec![0u8; 5 * 1024 * 1024 + 1]);
    let res = ureq::post(format!("{}/api/skills", rig.s.url))
        .header("authorization", format!("Bearer {}", rig.s.token))
        .config()
        .http_status_as_error(false)
        .build()
        .send_json(serde_json::json!({ "name": "big", "files": [{ "path": "SKILL.md", "data": "eA==" }, { "path": "blob.bin", "data": data }] }))
        .unwrap();
    let mut res = res;
    let body = res.body_mut().read_to_string().unwrap();
    assert!(body.contains("超过 5 MB"), "{body}");
}

/// default/main#487：两个 agent 的「自检这一个」同时做。假 agent 在 pair 模式下要等另一个自检也开始了才回答（最多 20 秒）：
/// 一个接一个做的话第一个要等满 20 秒，同时做几秒内两个都做完；结果各自只换自己那一项
#[test]
fn selftest_agents_run_concurrently() {
    let rig = Rig::new();
    // codex 也换成假脚本（找得到命令才能自检）
    let conf = rig.s.home.join(".board").join("config.toml");
    let fake = rig.fake.display().to_string();
    let text = std::fs::read_to_string(&conf).unwrap();
    std::fs::write(&conf, text.replace("[agents.codex]\ncmd = [\"board-test-no-such-command\"", &format!("[agents.codex]\ncmd = [\"{fake}\""))).unwrap();
    rig.mode("pair");
    let host = rig.host("mbp");
    let ready = |rig: &Rig| {
        rig.workspace()["hosts"].as_array().is_some_and(|h| {
            h.iter().any(|x| {
                x["name"] == "mbp" && x["online"] == true && x["agents"].as_array().is_some_and(|a| a.iter().filter(|a| a["found"] == true).count() == 2)
            })
        })
    };
    wait_until("mbp 上线、两个 agent 都找到", Duration::from_secs(20), || ready(&rig));
    let ask = |agent: &str| {
        let mut store = board_core::Store::open(&rig.s.db).unwrap();
        store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.host_selftest("mbp", Some(agent), "octocat")).unwrap()
    };
    ask("claude");
    let h = ask("codex");
    assert_eq!(h.selftest.asks.len(), 2, "两个请求同时在：{:?}", h.selftest.asks);
    let begun = Instant::now();
    let done = |rig: &Rig| {
        let h = rig.workspace()["hosts"][0].clone();
        let agents = h["selftest"]["items"].as_array().map(|i| i.iter().filter(|i| i["kind"] == "agent" && i["ok"] == true).count()).unwrap_or(0);
        (h["selftest"]["asks"].is_null() && agents == 2).then_some(h)
    };
    while done(&rig).is_none() && begun.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(200));
    }
    let Some(h) = done(&rig) else {
        let ws = rig.workspace();
        let (_, out) = stop(host);
        panic!("两个自检没在 15 秒内一起做完（一个接一个做时第一个要等 20 秒）：{}\n{out}", ws["hosts"][0]["selftest"]);
    };
    let keys: Vec<&str> = h["selftest"]["items"].as_array().unwrap().iter().filter(|i| i["kind"] == "agent").map(|i| i["key"].as_str().unwrap()).collect();
    assert_eq!(keys, vec!["claude", "codex"], "{h}");
    assert!(!h["selftest"]["items"].as_array().unwrap().iter().any(|i| i["kind"] == "git"), "单查 agent 不查 git：{h}");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    // 两个都开始了才有一个做完
    let first_done = out.find("自检做完").expect(&out);
    assert_eq!(out[..first_done].matches("请求自检").count(), 2, "{out}");
}

/* ------------------------------ MCP 共用配置（#187） ------------------------------ */

/// 在服务端加一个 stdio MCP 服务器（带一个密钥）：B 上 Claude Code（经 claude mcp add-json）、Codex（config.toml）
/// 的用户级配置里都出现；列表接口、board host 的输出里看不到密钥原文；B 上已有同名的换成共用配置里的（原来的存进备份）；删掉后同步加的删掉、用户自己的留着。
/// 两个 agent 都是假脚本，不执行本机真实的 claude、codex
#[test]
fn mcp_servers_sync_to_claude_and_codex() {
    let rig = Rig::new();
    let home = rig.s.home.clone();
    // codex 也换成假脚本（找得到命令才同步）；dsh 仍是不存在的命令
    let conf = home.join(".board").join("config.toml");
    let fake = rig.fake.display().to_string();
    let text = std::fs::read_to_string(&conf).unwrap();
    let text = text.replace("[agents.codex]\ncmd = [\"board-test-no-such-command\"", &format!("[agents.codex]\ncmd = [\"{fake}\""));
    std::fs::write(&conf, text).unwrap();
    // B 上 Codex 本来就有一个同名的 shared 和一个 mine（都是用户自己加的）
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    std::fs::write(home.join(".codex/config.toml"), "[mcp_servers.mine]\ncommand = \"mine\"\n\n[mcp_servers.shared]\ncommand = \"user-own\"\n").unwrap();
    let host = rig.host("mbp");
    let online = |rig: &Rig| rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true));
    wait_until("mbp 上线", Duration::from_secs(20), || online(&rig));
    // MCP 默认「不改」：改成用服务器的
    rig.set_host("mbp", serde_json::json!({ "syncMcp": true }));
    let secret = "sk-live-0123456789abcdef";
    let put = |name: &str| {
        let mut store = board_core::Store::open(&rig.s.db).unwrap();
        let srv: board_core::mcp::McpServer = serde_json::from_value(serde_json::json!({
            "name": name, "kind": "stdio", "command": "npx", "args": ["-y", "db-mcp"],
            "env": [{ "key": "DB_URL", "value": "postgres://db" }, { "key": "DB_TOKEN", "value": secret, "secret": true }],
        }))
        .unwrap();
        store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.mcp_put(srv, "octocat", "界面")).unwrap();
    };
    put("db");
    put("shared");
    let last = |rig: &Rig| rig.workspace()["hosts"][0]["sync"]["last"]["mcp"].clone();
    wait_until("db、shared 同步到两个 agent", Duration::from_secs(15), || {
        let m = last(&rig);
        m["state"] == "synced" && m["count"] == 2 && m["agents"].as_array().is_some_and(|a| a.len() == 2)
    });
    let claude: Value = serde_json::from_str(&std::fs::read_to_string(home.join(".claude.json")).unwrap()).unwrap();
    assert_eq!(claude["mcpServers"]["db"]["command"], "npx");
    assert_eq!(claude["mcpServers"]["db"]["env"]["DB_TOKEN"], secret);
    let codex = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap();
    assert!(codex.contains("[mcp_servers.db]") && codex.contains(secret) && codex.contains("[mcp_servers.mine]"), "{codex}");
    // Codex 上同名的 shared 是用户自己的：原来的存进备份，换成共用配置里的
    assert!(codex.contains("[mcp_servers.shared]") && !codex.contains("user-own"), "{codex}");
    assert_eq!(last(&rig)["replaced"], serde_json::json!(["shared"]));
    let saved = std::fs::read_to_string(home.join(".board").join("host").join("mcp-backup.json")).unwrap();
    assert!(saved.contains("user-own"), "{saved}");
    // dsh 找不到命令，不报；列表接口只给界面，并只给密钥末尾 4 位
    let list = rig.ui_get("/api/mcp").to_string();
    assert!(!list.contains(secret) && list.contains("cdef"), "{list}");
    let (code, body) = get_raw(&format!("{}/api/mcp", rig.s.url), &rig.s.token);
    assert_eq!(code, 401, "{body}");
    assert!(body.contains("NOT_LOGGED_IN") && !body.contains(secret), "{body}");
    // 密钥原文只给 board host 的令牌接口，而且只给这台机器上报时用的令牌
    let (code, body) = get_raw(&format!("{}/api/hosts/mbp/mcp", rig.s.url), &rig.s.token);
    assert_eq!(code, 200, "{body}");
    assert!(body.contains(secret));
    // 另一个令牌（没绑到这台机器）、机器名不对：都拿不到原文
    let other = {
        let store = board_core::Store::open(&rig.s.db).unwrap();
        board_server::auth::create_token_for(store.conn(), "agent 用的", None, board_core::now_ms()).unwrap().1
    };
    let (code, body) = get_raw(&format!("{}/api/hosts/mbp/mcp", rig.s.url), &other);
    assert_eq!(code, 401, "别的令牌不能取原文：{body}");
    assert!(body.contains("NOT_LOGGED_IN") && !body.contains(secret), "{body}");
    let (code, body) = get_raw(&format!("{}/api/hosts/nope/mcp", rig.s.url), &rig.s.token);
    assert_eq!(code, 401, "机器不存在：{body}");
    assert!(!body.contains(secret), "{body}");
    // 删掉 db：同步加的删掉，用户自己的 mine 留着
    {
        let mut store = board_core::Store::open(&rig.s.db).unwrap();
        store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.mcp_rm("db")).unwrap();
    }
    wait_until("db 从两个 agent 删掉", Duration::from_secs(15), || {
        let codex = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap_or_default();
        let claude = std::fs::read_to_string(home.join(".claude.json")).unwrap_or_default();
        !codex.contains("mcp_servers.db") && !claude.contains("\"db\"")
    });
    let codex = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap();
    assert!(codex.contains("[mcp_servers.mine]") && codex.contains("[mcp_servers.shared]"), "用户自己的 mine 留着，换过来的 shared 还在库里：{codex}");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("MCP：加上 claude 的 MCP 服务器 db"), "{out}");
    assert!(!out.contains(secret), "board host 的输出里没有密钥原文：{out}");
    // 本机的 board host 日志、派发日志目录里也没有
    for e in std::fs::read_dir(home.join(".board").join("host").join("logs")).unwrap().flatten() {
        assert!(!std::fs::read_to_string(e.path()).unwrap_or_default().contains(secret), "{}", e.path().display());
    }
}


/* ------------------------------ 结构化事件（会话「过程」，#184） ------------------------------ */

/// #184 验收：正在跑的派发 5 秒内在会话里看得到第一条消息和工具调用（ACP 的 session/update），不用等它结束；
/// 有新事件时推送带上派发 ID；工具结果后到时合进同一条；结束后有用量；异常退出的评论里写最后几个事件、原始输出折叠在后面；
/// 「原始输出」照旧是转写后的一行一行
#[test]
fn structured_events_reach_the_session_while_running() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let host = rig.host("mbp");
    rig.online("mbp");
    rig.mode("stream");

    // 像界面一样订阅推送
    let sid = rig.ui_session();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let url = format!("{}/api/stream", rig.s.url);
    std::thread::spawn(move || {
        use std::io::BufRead;
        let Ok(res) = ureq::get(&url).header("cookie", format!("board_session={sid}")).call() else { return };
        for line in std::io::BufReader::new(res.into_body().into_reader()).lines() {
            let Ok(line) = line else { return };
            if tx.send(line).is_err() {
                return;
            }
        }
    });

    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let d = r.json()["id"].as_i64().unwrap();
    let streamed = rig.fake.parent().unwrap().join("streamed");
    wait_until("agent 写出前两个事件", Duration::from_secs(15), || streamed.exists());
    let begun = Instant::now();
    let session = |q: &str| rig.ui_get(&format!("/api/sessions/{d}{q}"));
    // 假 agent 先打的几行（提示词、环境变量）不是 JSON：记成 text，原样保留
    let structured = |v: &Value| -> Vec<Value> {
        v["parts"][0]["events"].as_array().map(|e| e.iter().filter(|x| x["kind"] != "text").cloned().collect()).unwrap_or_default()
    };
    wait_until("会话里有了消息和工具调用", Duration::from_secs(5), || structured(&session("")).len() >= 2);
    assert!(begun.elapsed() < Duration::from_secs(5));
    let v = session("");
    let part = &v["parts"][0];
    assert_eq!(part["fmt"], "acp");
    // 登录 shell 自己打的提示（作业控制、sudo 提示）不是 agent 的输出：不进会话的过程（#232）
    let texts: Vec<&str> = part["events"].as_array().unwrap().iter().filter_map(|e| e["text"].as_str()).collect();
    assert!(texts.iter().all(|t| !t.contains("no job control") && !t.contains("sudo")), "{part}");
    assert!(part["events"][0]["kind"] == "text" && part["events"][0]["text"].as_str().unwrap().starts_with("prompt: "), "{part}");
    let evs = structured(&v);
    assert_eq!((evs[0]["kind"].as_str(), evs[0]["text"].as_str()), (Some("message"), Some("先领卡，再跑测试。")));
    assert_eq!((evs[1]["kind"].as_str(), evs[1]["tool"].as_str(), evs[1]["args"].as_str()), (Some("tool"), Some("shell"), Some("cargo test")));
    assert!(evs[1]["ok"].is_null(), "还没有结果：{evs:?}");
    assert!(evs[1].get("call").is_none(), "调用标识不给界面");
    let runs = v["runs"].as_i64().unwrap();
    // 推送：带上有新事件的派发
    let pushed = format!("\"ran\":[{d}]");
    let mut seen = false;
    let until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < until {
        if let Ok(line) = rx.recv_timeout(Duration::from_millis(200)) {
            if line.contains(&pushed) {
                seen = true;
                break;
            }
        }
    }
    assert!(seen, "推送里有 {pushed}");

    // 出结果、异常退出
    std::fs::write(rig.fake.parent().unwrap().join("go"), "").unwrap();
    wait_until("#1 异常退出", Duration::from_secs(15), || ended(&rig.show(1), "异常退出"));
    let inc = session(&format!("?since={runs}"));
    let evs = inc["parts"][0]["events"].as_array().unwrap().clone();
    assert_eq!(evs.iter().map(|e| e["kind"].as_str().unwrap()).collect::<Vec<_>>(), ["tool", "result"], "增量：改过的工具调用和新的结果：{evs:?}");
    assert_eq!((evs[0]["ok"].as_bool(), evs[0]["out"].as_str(), evs[0]["code"].as_i64()), (Some(false), Some("test failed"), Some(101)));
    assert_eq!((evs[1]["ok"].as_bool(), evs[1]["cost"].as_f64(), evs[1]["tokensIn"].as_i64(), evs[1]["tokensOut"].as_i64()), (Some(false), Some(0.5), Some(100), Some(10)));
    assert_eq!(structured(&session("")).len(), 3, "工具结果合进同一条");
    // 评论：最后几个事件，原始输出折叠
    let c = activity(&rig.show(1));
    let comment = c.iter().find(|t| t.contains("agent 异常退出（退出码 3）")).unwrap_or_else(|| panic!("{c:?}"));
    assert!(comment.contains("个事件：") && comment.contains("▸ shell  cargo test  ✗ test failed"), "{comment}");
    assert!(comment.contains("agent：先领卡，再跑测试。") && comment.contains("■ 结束 · 出错：输出长度到了上限"), "{comment}");
    assert!(comment.contains("<details><summary>原始输出最后"), "{comment}");
    // 原始输出照旧是转写后的一行一行
    let log = rig.dispatch_log(d);
    assert!(log.iter().any(|l| l == "▸ shell  cargo test"), "{log:?}");
    assert!(log.iter().any(|l| l == "  ✗ test failed"), "{log:?}");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}

/// agent 握手之后没说一句 ACP 的话就崩了：格式照样是 acp，打到输出里的文字记成 text 事件，
/// 评论里写退出码和最后几行
#[test]
fn agents_that_crash_without_acp_output_still_get_a_comment() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let host = rig.host("mbp");
    rig.online("mbp");
    rig.mode("crash");
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--json"]);
    let d = r.json()["id"].as_i64().unwrap();
    wait_until("#1 异常退出", Duration::from_secs(15), || ended(&rig.show(1), "异常退出"));
    wait_until("格式报上来", Duration::from_secs(20), || rig.ui_get(&format!("/api/sessions/{d}"))["parts"][0]["fmt"] == "acp");
    let v = rig.ui_get(&format!("/api/sessions/{d}"));
    let texts: Vec<&str> = v["parts"][0]["events"].as_array().unwrap().iter().filter(|e| e["kind"] == "text").filter_map(|e| e["text"].as_str()).collect();
    assert!(texts.contains(&"boom") && texts.iter().any(|t| t.contains("这一轮结束之前就退出了")), "{texts:?}");
    let c = activity(&rig.show(1));
    assert!(c.iter().any(|t| t.contains("退出码 3") && t.contains("boom")), "{c:?}");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}


/// 任意机器、改派（PRD §9.1）：`board dispatch <ID> --any` 不指定机器，服务端分给在线的那台，它照常开始、交审；
/// `--move --any` 把指定机器的排队派发交给服务端挑
#[test]
fn any_host_dispatch_and_move_end_to_end() {
    let rig = Rig::new();
    for t in ["一", "二"] {
        assert_eq!(rig.board(&["new", t]).code, 0);
    }
    // 还没有机器：拒绝
    assert_eq!(rig.board(&["dispatch", "1", "--any", "--json"]).error_code(), "NO_SUCH_HOST");
    let host = rig.host("mbp");
    wait_until("mbp 上线", Duration::from_secs(20), || {
        rig.workspace()["hosts"].as_array().is_some_and(|h| h.iter().any(|x| x["name"] == "mbp" && x["online"] == true))
    });
    assert_eq!(rig.board(&["dispatch", "1", "--any", "--host", "mbp", "--json"]).error_code(), "USAGE");
    rig.mode("review");
    let r = rig.board(&["dispatch", "1", "--any", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let d = r.json();
    assert_eq!((d["any"].as_bool(), d["host"].as_str(), d["agent"].as_str()), (Some(true), Some("mbp"), Some("claude")), "创建时就分给了唯一在线、有空位的机器：{d}");
    wait_until("#1 交审", Duration::from_secs(15), || ended(&rig.show(1), "已交审"));
    assert!(activity(&rig.show(1)).iter().any(|t| t.contains("任意机器：分给 mbp · Claude Code")), "{:?}", activity(&rig.show(1)));
    // 改派：暂停接单时派给 mbp 的排着；交给任意机器后没有能开始的机器，接着排（机器是空的）
    rig.ui_post("/api/hosts/pause-all", serde_json::json!({ "paused": true }));
    let r = rig.board(&["dispatch", "2", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let r = rig.board(&["dispatch", "2", "--move", "--any", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let m = r.json();
    assert_eq!((m["any"].as_bool(), m["host"].as_str(), m["state"].as_str()), (Some(true), Some(""), Some("queued")), "{m}");
    // 恢复接单：分回 mbp，照常做完
    rig.ui_post("/api/hosts/pause-all", serde_json::json!({ "paused": false }));
    wait_until("#2 交审", Duration::from_secs(20), || ended(&rig.show(2), "已交审"));
    assert!(activity(&rig.show(2)).iter().any(|t| t.contains("改派给任意机器")), "{:?}", activity(&rig.show(2)));
    let (code, _) = stop(host);
    assert_eq!(code, 0);
}

fn git_in(dir: &Path, args: &[&str]) {
    let ok = common::git_cmd(dir)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?} 在 {} 失败", dir.display());
}

/// 派发前更新代码（PRD §9.1）：项目目录是有 origin 的仓库时，board host 先拉最新、备好这个会话的 worktree，
/// agent 在 worktree 里启动，读到的是远端刚推上来的内容；拉不到时不启动 agent，这台机器先不接这个项目的卡
#[test]
fn host_fetches_and_starts_the_agent_in_a_fresh_worktree() {
    let rig = Rig::new();
    for t in ["一", "二", "三"] {
        assert_eq!(rig.board(&["new", t]).code, 0);
    }
    // 「远端」裸仓库、往里推提交的上游克隆、机器上的项目目录（克隆）
    let root = rig.repo.parent().unwrap().to_path_buf();
    let origin = root.join("origin.git");
    std::fs::create_dir(&origin).unwrap();
    git_in(&origin, &["init", "-q", "--bare", "-b", "main"]);
    git_in(&root, &["clone", "-q", origin.to_str().unwrap(), "up"]);
    let up = root.join("up");
    std::fs::write(up.join("AGENTS.md"), "v1\n").unwrap();
    git_in(&up, &["add", "."]);
    git_in(&up, &["commit", "-q", "-m", "v1"]);
    git_in(&up, &["push", "-q", "origin", "HEAD:main"]);
    git_in(&root, &["clone", "-q", origin.to_str().unwrap(), rig.repo.to_str().unwrap()]);
    let url = origin.to_str().unwrap().to_string();
    board_core::Store::open(&rig.s.db).unwrap().write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.set_repo_branch("default", Some(&url), None)).unwrap();
    let host = rig.host("mbp");
    rig.online("mbp");
    // 项目目录：<工作空间>/default（装置把刚才的克隆挪到了这里）
    let proj = rig.ws().join("default");
    // 机器克隆之后远端又有了新提交
    std::fs::write(up.join("AGENTS.md"), "v2\n").unwrap();
    git_in(&up, &["commit", "-q", "-am", "v2"]);
    git_in(&up, &["push", "-q", "origin", "HEAD:main"]);
    rig.mode("review");
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let d1 = r.json()["id"].as_i64().unwrap();
    wait_until("#1 交审", Duration::from_secs(20), || ended(&rig.show(1), "已交审"));
    // 目录名：名字的 / 换成 -，再加名字的 SHA-256 前 8 位（code.rs 的 dir_name，#508）
    let hash: String = {
        use sha2::Digest;
        sha2::Sha256::digest(b"mbp/opus-5.5").iter().take(4).map(|b| format!("{b:02x}")).collect()
    };
    let wt = rig.ws().join("default.wt").join(format!("mbp-opus-5.5-{hash}"));
    assert_eq!(std::fs::read_to_string(wt.join("AGENTS.md")).unwrap(), "v2\n", "worktree 停在刚拉下来的提交上");
    assert_eq!(std::fs::read_to_string(proj.join("AGENTS.md")).unwrap(), "v1\n", "项目主目录不动");
    let local = std::fs::read_to_string(log_file(&rig.s.home, d1)).unwrap();
    assert!(local.contains("代码已经备好：当前目录就是你这个会话的 worktree，停在刚拉下来的 origin/main 上"), "{local}");
    // 用完留着（#622）：会话结束、里面没有没推的改动，board host 把它解锁，下一个会话（换了名字也一样）接手
    let locked = || {
        let out = common::git_cmd(&proj).args(["worktree", "list", "--porcelain"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).contains("locked mbp/opus-5.5")
    };
    wait_until("会话结束后 worktree 解锁", Duration::from_secs(20), || !locked());
    assert!(wt.join("AGENTS.md").exists(), "worktree 留着");
    // 拉不到最新代码：不启动 agent，派发结束并写明原因；上报之后这台机器接不了这个项目的卡
    git_in(&proj, &["remote", "set-url", "origin", "/nonexistent/origin.git"]);
    let r = rig.board(&["dispatch", "2", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    wait_until("#2 的派发结束", Duration::from_secs(20), || ended(&rig.show(2), "异常退出"));
    assert!(activity(&rig.show(2)).iter().any(|t| t.contains("拉不到") && t.contains("没有启动 agent")), "{:?}", activity(&rig.show(2)));
    wait_until("机器报上来拉取失败", Duration::from_secs(20), || {
        rig.workspace()["blocks"].as_array().is_some_and(|b| b.iter().any(|x| x["host"] == "mbp" && x["why"].as_str().is_some_and(|w| w.contains("拉不到最新代码"))))
    });
    assert_eq!(rig.board(&["dispatch", "3", "--host", "mbp", "--json"]).error_code(), "BOARD_NOT_ON_HOST");
    let (code, _) = stop(host);
    assert_eq!(code, 0);
}

/// 半成品交接（PRD §9.1）：agent 异常退出时 worktree 里还有没提交的文件，board host 把它保存成 wip/<白板>/<ID> 推到远端，
/// 卡片上多一条评论，最后一行是「未完成的改动：wip/main/1」；接手的 agent 从这条分支接着做
#[test]
fn host_saves_unpushed_work_as_a_wip_branch_and_comments() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let root = rig.repo.parent().unwrap().to_path_buf();
    let origin = root.join("origin.git");
    std::fs::create_dir(&origin).unwrap();
    git_in(&origin, &["init", "-q", "--bare", "-b", "main"]);
    git_in(&root, &["clone", "-q", origin.to_str().unwrap(), "up"]);
    let up = root.join("up");
    std::fs::write(up.join("AGENTS.md"), "v1\n").unwrap();
    git_in(&up, &["add", "."]);
    git_in(&up, &["commit", "-q", "-m", "v1"]);
    git_in(&up, &["push", "-q", "origin", "HEAD:main"]);
    git_in(&root, &["clone", "-q", origin.to_str().unwrap(), rig.repo.to_str().unwrap()]);
    let host = rig.host("mbp");
    rig.online("mbp");
    std::fs::write(rig.fake.with_file_name("leave"), "做到一半的内容\n").unwrap();
    rig.mode("crash");
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    wait_until("#1 异常退出", Duration::from_secs(20), || ended(&rig.show(1), "异常退出"));
    wait_until("卡片上有 wip 评论", Duration::from_secs(20), || {
        rig.show(1)["activity"].as_array().is_some_and(|a| a.iter().any(|x| x["text"].as_str().is_some_and(|t| t.trim_end().ends_with("未完成的改动：wip/main/1"))))
    });
    let c = rig.show(1);
    let text = c["activity"].as_array().unwrap().iter().filter_map(|x| x["text"].as_str()).find(|t| t.contains("已经保存到分支")).unwrap().to_string();
    assert!(text.contains("board host（mbp）") && text.contains("1 个没提交的文件（half.txt）") && text.contains("退出码"), "{text}");
    // 远端真的有这条分支，里面是那个文件
    git_in(&up, &["fetch", "-q", "origin"]);
    let out = common::git_cmd(&up).args(["show", "origin/wip/main/1:half.txt"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "做到一半的内容\n");
    let (code, _) = stop(host);
    assert_eq!(code, 0);
}

/// 假 git：`clone`、`fetch`、`push` 之前先睡 `$FAKE_DIR/slow-<子命令>` 里写的秒数（没有这个文件就不睡），再交给真的 git。
/// 返回把它放在最前面的 PATH：board host 和它起的 agent 跑的 git 都经过它
fn slow_git(rig: &Rig) -> String {
    let out = Command::new("sh").args(["-c", "command -v git"]).output().unwrap();
    let real = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert!(!real.is_empty(), "找不到 git");
    let dir = rig.fake.with_file_name("slow-git");
    std::fs::create_dir_all(&dir).unwrap();
    let script = format!(
        "#!/bin/sh\nfor a in \"$@\"; do\n  case \"$a\" in\n    clone|fetch|push) [ -f \"$FAKE_DIR/slow-$a\" ] && sleep \"$(cat \"$FAKE_DIR/slow-$a\")\"; break ;;\n  esac\ndone\nexec \"{real}\" \"$@\"\n"
    );
    let git = dir.join("git");
    std::fs::write(&git, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
    format!("{}:{}", dir.display(), std::env::var("PATH").unwrap_or_default())
}

/// 让 `clone` / `fetch` / `push` 每次都先睡 `secs` 秒（`None`：不睡）
fn slow(rig: &Rig, cmd: &str, secs: Option<u64>) {
    let f = rig.fake.with_file_name(format!("slow-{cmd}"));
    match secs {
        Some(s) => std::fs::write(f, s.to_string()).unwrap(),
        None => {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// 卡住的 git 要睡多久：默认 8 秒（上报间隔 0.5 秒，主循环等它时上报会停 8 秒）；`HOST_SLOW_GIT_SECS` 可以改长，
/// 例如照卡片 #680 的验收标准手动跑一次 70 秒的克隆（push、fetch 超过 30 秒会被 `FETCH_LIMIT` 停掉，推 wip 的用例只能跑 30 秒以内）
fn slow_secs() -> u64 {
    std::env::var("HOST_SLOW_GIT_SECS").ok().and_then(|s| s.trim().parse().ok()).unwrap_or(8)
}

/// 卡住期间允许的最长上报间隔（毫秒）：比 git 卡住的时间短 2 秒以上，最多 6 秒。主循环里还有别的同步步骤（上报本身、
/// 重新检查、本地的目录检查），机器忙时会把间隔拉到 3 秒多；git 卡住时还在主循环里等的话，间隔至少是卡住的时长
fn gap_limit() -> i64 {
    6000.min(slow_secs() as i64 * 1000 - 2000)
}

/// 在后台每 100 毫秒看一次服务端记的这台机器最近一次上报的时间（`hosts.beat_at`）。`max_gap` 结束观察，
/// 返回看到的相邻两次上报的最长间隔（毫秒），算到结束那一刻为止：主循环卡住时最后这一段也算进去
struct Beats {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    job: std::thread::JoinHandle<i64>,
}

impl Beats {
    fn watch(rig: &Rig, host: &str) -> Beats {
        use std::sync::atomic::{AtomicBool, Ordering};
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let (db, host, quit) = (rig.s.db.clone(), host.to_string(), stop.clone());
        let job = std::thread::spawn(move || {
            let store = board_core::Store::open(&db).unwrap();
            let at = || store.conn().query_row("SELECT beat_at FROM hosts WHERE name = ?1", [&host], |r| r.get::<_, i64>(0)).ok();
            let mut last = at();
            let mut max = 0;
            while !quit.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(100));
                if let Some(now) = at() {
                    if let Some(prev) = last.filter(|p| *p != now) {
                        max = max.max(now - prev);
                    }
                    last = Some(now);
                }
            }
            last.map_or(max, |l| max.max(board_core::now_ms() - l))
        });
        Beats { stop, job }
    }

    fn max_gap(self) -> i64 {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        self.job.join().unwrap()
    }
}

/// 起 mbp，PATH 换成 `path`（前面放着假 git）
fn host_path(rig: &Rig, path: &str) -> HostChild {
    rig.ws_ready();
    let ws = format!("--workspace={}", rig.ws().display());
    rig.spawn_host_env(&["host", "--name", "mbp", &ws], false, &[("PATH", path)])
}

/// 一个有一个提交（README.md）的「远端」裸仓库 `<临时目录>/<name>.git`，返回它的路径
fn bare_origin(rig: &Rig, name: &str) -> PathBuf {
    let root = rig.repo.parent().unwrap().to_path_buf();
    let origin = root.join(format!("{name}.git"));
    std::fs::create_dir(&origin).unwrap();
    git_in(&origin, &["init", "-q", "--bare", "-b", "main"]);
    let up = root.join(format!("{name}-up"));
    git_in(&root, &["clone", "-q", origin.to_str().unwrap(), up.to_str().unwrap()]);
    std::fs::write(up.join("README.md"), "v1\n").unwrap();
    git_in(&up, &["add", "."]);
    git_in(&up, &["commit", "-q", "-m", "v1"]);
    git_in(&up, &["push", "-q", "origin", "HEAD:main"]);
    origin
}

/// 服务端上 mbp 报上来的 `board` 那块白板的目录
fn host_dir_of(rig: &Rig, board: &str) -> Value {
    let ws = rig.workspace();
    let hosts = ws["hosts"].as_array().cloned().unwrap_or_default();
    let h = hosts.iter().find(|h| h["name"] == "mbp").cloned().unwrap_or(Value::Null);
    h["dirs"].as_array().and_then(|d| d.iter().find(|d| d["board"] == board).cloned()).unwrap_or(Value::Null)
}

/// 卡片 #680：派发在跑时服务端上新建了带仓库地址的项目，board host 在后台克隆，不在主循环里等：克隆卡住期间照常上报
/// （服务端不判这台机器掉线、不结束在跑的派发），目录报成「正在克隆」；克隆完目录摆好、报上去
#[test]
fn host_keeps_reporting_while_a_new_project_clones() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let path = slow_git(&rig);
    let origin = bare_origin(&rig, "big");
    let host = host_path(&rig, &path);
    rig.online("mbp");
    // agent 一直睡着（120 秒，比卡住的克隆长）：派发在跑
    rig.mode("quiet");
    rig.dispatch_running(1);
    let secs = slow_secs();
    slow(&rig, "clone", Some(secs));
    let beats = Beats::watch(&rig, "mbp");
    let url = origin.to_str().unwrap().to_string();
    board_core::Store::open(&rig.s.db)
        .unwrap()
        .write(board_core::now_ms(), board_core::Origin::ui(None), |w| {
            let first = board_core::NewBoard { name: "主白板".into(), key: "main".into(), desc: String::new() };
            w.create_project("大仓库", "big", "", None, first)?;
            w.set_repo_branch("big", Some(&url), None)
        })
        .unwrap();
    wait_until("服务端看到 big 正在克隆", Duration::from_secs(20), || {
        let d = host_dir_of(&rig, "big/main");
        d["status"] == "missing" && d["clone"]["state"] == "running"
    });
    let dir = rig.ws().join("big");
    wait_until("克隆完", Duration::from_secs(secs + 30), || dir.join("README.md").exists());
    wait_until("服务端看到 big 的目录摆好了", Duration::from_secs(20), || {
        let d = host_dir_of(&rig, "big/main");
        d["status"] == "ok" && d["clone"]["state"] == "done"
    });
    let gap = beats.max_gap();
    assert!(gap < gap_limit(), "克隆期间上报停了 {gap} 毫秒");
    let c = rig.show(1);
    assert_eq!(c["holder"], "mbp/opus-5.5", "派发还在跑：{:?}", activity(&c));
    assert!(!activity(&c).iter().any(|t| t.starts_with("派发结束")), "{:?}", activity(&c));
    let (code, _) = stop(host);
    assert_eq!(code, 0);
}

/// 卡片 #680：远端卡住时（push、fetch 一次要等好几秒），派发结束的收尾（推 wip 分支、评论、解锁 worktree）和拉取失败后的重试
/// 都在后台做：期间照常上报。结果和以前一样：wip 分支推上去、卡片上有评论，而且评论在派发结束之前；拉成了恢复接这个项目的卡
#[test]
fn host_keeps_reporting_while_push_and_fetch_hang() {
    let rig = Rig::new();
    for t in ["一", "二"] {
        assert_eq!(rig.board(&["new", t]).code, 0);
    }
    let path = slow_git(&rig);
    let origin = bare_origin(&rig, "origin");
    let root = rig.repo.parent().unwrap().to_path_buf();
    git_in(&root, &["clone", "-q", origin.to_str().unwrap(), rig.repo.to_str().unwrap()]);
    // 项目设了仓库地址，服务端才按拉取失败拦这台机器
    let url = origin.to_str().unwrap().to_string();
    board_core::Store::open(&rig.s.db).unwrap().write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.set_repo_branch("default", Some(&url), None)).unwrap();
    let host = host_path(&rig, &path);
    rig.online("mbp");
    let secs = slow_secs();
    // 1. agent 留下没提交的文件后异常退出：收尾推 wip 分支，push 要等好几秒。从 agent 起来之后开始量
    //    （开始派发时的拉取、建 worktree 由 host_keeps_reporting_while_a_dispatch_prepares_code 管）
    std::fs::write(rig.fake.with_file_name("leave"), "做到一半的内容\n").unwrap();
    rig.mode("crashgo");
    slow(&rig, "push", Some(secs));
    let r = rig.board(&["dispatch", "1", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    wait_until("agent 起来了", Duration::from_secs(30), || rig.fake.with_file_name("ready").exists());
    let beats = Beats::watch(&rig, "mbp");
    std::fs::write(rig.fake.with_file_name("go"), "").unwrap();
    wait_until("#1 异常退出", Duration::from_secs(secs + 30), || ended(&rig.show(1), "异常退出"));
    let gap = beats.max_gap();
    assert!(gap < gap_limit(), "推 wip 分支期间上报停了 {gap} 毫秒");
    let acts = activity(&rig.show(1));
    let wip = acts.iter().position(|t| t.contains("已经保存到分支") && t.trim_end().ends_with("未完成的改动：wip/main/1"));
    let end = acts.iter().position(|t| t.starts_with("派发结束"));
    assert!(wip.is_some() && wip < end, "wip 评论在派发结束之前：{acts:?}");
    let out = common::git_cmd(&root.join("origin-up")).args(["fetch", "-q", "origin"]).status().unwrap();
    assert!(out.success());
    let show = common::git_cmd(&root.join("origin-up")).args(["show", "origin/wip/main/1:half.txt"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&show.stdout), "做到一半的内容\n");
    slow(&rig, "push", None);
    // 2. 拉不到最新代码：派发前的拉取失败，记下来报给服务端
    let proj = rig.ws().join("default");
    git_in(&proj, &["remote", "set-url", "origin", "/nonexistent/origin.git"]);
    rig.mode("review");
    let _ = std::fs::remove_file(rig.fake.with_file_name("go"));
    let r = rig.board(&["dispatch", "2", "--host", "mbp", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let blocked = |rig: &Rig| {
        rig.workspace()["blocks"].as_array().is_some_and(|b| b.iter().any(|x| x["host"] == "mbp" && x["why"].as_str().is_some_and(|w| w.contains("拉不到最新代码"))))
    };
    wait_until("机器报上来拉取失败", Duration::from_secs(20), || blocked(&rig));
    // 3. 远端修好了，界面上点「重新检查」：马上在后台重试拉取，fetch 要等好几秒，期间照常上报；拉成了恢复接这个项目的卡
    git_in(&proj, &["remote", "set-url", "origin", origin.to_str().unwrap()]);
    slow(&rig, "fetch", Some(secs));
    let beats = Beats::watch(&rig, "mbp");
    board_core::Store::open(&rig.s.db).unwrap().write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.host_ask("mbp", "recheck", false, "octocat")).unwrap();
    wait_until("拉取恢复", Duration::from_secs(secs + 30), || !blocked(&rig));
    let gap = beats.max_gap();
    assert!(gap < gap_limit(), "重试拉取期间上报停了 {gap} 毫秒");
    let (code, out) = stop(host);
    assert_eq!(code, 0);
    assert!(out.contains("又能拉到最新代码了") && out.contains("已经保存到分支 wip/main/1"), "{out}");
}

/// 打开 mbp 的自动接单（默认全天），领取规则：带 `label` 的卡交给 claude
fn auto_claim(rig: &Rig, label: &str) {
    let rule = board_core::ClaimRule { op: "in".into(), labels: vec![label.into()], agent: "claude".into(), ..Default::default() };
    let patch = board_core::HostPatch { rules: Some(vec![rule]), auto: Some(true), ..Default::default() };
    let mut store = board_core::Store::open(&rig.s.db).unwrap();
    store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.create_label("default", label, None, false)).unwrap();
    store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.host_update("mbp", &patch)).unwrap();
}

/// 卡片 #679：开着自动接单、在接单时段里、但没有命中规则的卡（空闲时的常态）：board host 只在每次上报后要一次卡，
/// 不再每 200 毫秒空转一次 pull 加一次取任务；待办里出现命中规则的卡，下一次上报之后就领走
#[test]
fn idle_auto_claim_pulls_once_per_report() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "不命中"]).code, 0);
    rig.mode("review");
    rig.ws_ready();
    let ws = format!("--workspace={}", rig.ws().display());
    // 上报间隔 2 秒：主循环一轮 200 毫秒，空转的话 2 秒里要 10 次
    let host = rig.spawn_host_env(&["host", "--name", "mbp", &ws], false, &[("BOARD_HOST_INTERVAL", "2")]);
    rig.online("mbp");
    auto_claim(&rig, "自动");
    // 等它开始要卡（打开自动接单后的第一次上报），再数 8 秒
    wait_until("开始要卡", Duration::from_secs(20), || rig.s.state.pulls() > 0);
    let before = rig.s.state.pulls();
    std::thread::sleep(Duration::from_secs(8));
    let n = rig.s.state.pulls() - before;
    // 8 秒里上报 4 次；推送触发的取任务也可能要一次，最多翻倍
    assert!(n <= 8, "空闲时 8 秒里要了 {n} 次卡");
    // 出现一张命中规则的卡：下一次上报（2 秒）之后就领走
    assert_eq!(rig.board(&["new", "命中", "--label", "自动"]).code, 0);
    let t = Instant::now();
    wait_until("#2 被领走、交审", Duration::from_secs(15), || rig.show(2)["column"] == "review");
    assert!(t.elapsed() < Duration::from_secs(10), "用了 {:?}", t.elapsed());
    assert_eq!(rig.show(1)["column"], "todo", "不命中规则的不领");
    let (code, _) = stop(host);
    assert_eq!(code, 0);
}

/// 卡片 #679：自动接单领到的卡起不来（拉不到最新代码）时，这一轮不再接着领：只有一张卡记为异常退出，拉取失败马上报给服务端，
/// 之后不再把这个项目的卡派给这台机器；agent 不会因为连续异常退出被熔断
#[test]
fn a_failed_start_stops_the_round_and_reports_first() {
    let rig = Rig::new();
    let mut store = board_core::Store::open(&rig.s.db).unwrap();
    store.write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.create_label("default", "自动", None, false)).unwrap();
    drop(store);
    for t in ["一", "二", "三"] {
        assert_eq!(rig.board(&["new", t, "--label", "自动"]).code, 0);
    }
    let origin = bare_origin(&rig, "origin");
    let root = rig.repo.parent().unwrap().to_path_buf();
    git_in(&root, &["clone", "-q", origin.to_str().unwrap(), rig.repo.to_str().unwrap()]);
    let url = origin.to_str().unwrap().to_string();
    board_core::Store::open(&rig.s.db).unwrap().write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.set_repo_branch("default", Some(&url), None)).unwrap();
    rig.mode("review");
    let host = rig.host("mbp");
    rig.online("mbp");
    wait_until("服务端看到目录正常", Duration::from_secs(20), || host_dir_of(&rig, "default/main")["status"] == "ok");
    // 远端挪走了：地址没变（目录检查照样对得上），拉取失败
    std::fs::rename(&origin, root.join("origin.git.gone")).unwrap();
    let rule = board_core::ClaimRule { op: "in".into(), labels: vec!["自动".into()], agent: "claude".into(), ..Default::default() };
    let patch = board_core::HostPatch { rules: Some(vec![rule]), auto: Some(true), ..Default::default() };
    board_core::Store::open(&rig.s.db).unwrap().write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.host_update("mbp", &patch)).unwrap();
    let blocked = |rig: &Rig| {
        rig.workspace()["blocks"].as_array().is_some_and(|b| b.iter().any(|x| x["host"] == "mbp" && x["why"].as_str().is_some_and(|w| w.contains("拉不到最新代码"))))
    };
    wait_until("机器报上来拉取失败", Duration::from_secs(20), || blocked(&rig));
    // 再等几次上报：不再领这个项目的卡
    std::thread::sleep(Duration::from_secs(3));
    let store = board_core::Store::open(&rig.s.db).unwrap();
    let all = store.read(|r| r.host_recent(1, 50)).unwrap();
    // 会话开始时服务端把三张一次排好；第一张起不来，排在后面的两张跟着取消（没跑 agent），不算异常退出
    let crashed = all.iter().filter(|d| d.result.as_deref() == Some("crashed")).count();
    assert_eq!(crashed, 1, "只有一张异常退出：{all:?}");
    assert!(all.iter().all(|d| matches!(d.result.as_deref(), Some("crashed") | Some("canceled"))), "{all:?}");
    let todo = (1..=3).filter(|i| rig.show(*i)["column"] == "todo").count();
    assert_eq!(todo, 2, "另外两张还在待办");
    let h = rig.workspace()["hosts"][0].clone();
    let claude = h["agents"].as_array().unwrap().iter().find(|a| a["id"] == "claude").cloned().unwrap();
    assert_ne!(claude["tripped"], true, "没有被熔断：{claude}");
    let (code, _) = stop(host);
    assert_eq!(code, 0);
}

/// 卡片 #731：开始派发时的准备代码（`git fetch`、备 worktree）在后台做，主循环照常上报：fetch 卡住期间上报不停，
/// 服务端照样当派发在跑；准备完才启动 agent，agent 在备好的 worktree 里起来
#[test]
fn host_keeps_reporting_while_a_dispatch_prepares_code() {
    let rig = Rig::new();
    for t in ["一", "二", "三"] {
        assert_eq!(rig.board(&["new", t]).code, 0);
    }
    let path = slow_git(&rig);
    let origin = bare_origin(&rig, "origin");
    let root = rig.repo.parent().unwrap().to_path_buf();
    git_in(&root, &["clone", "-q", origin.to_str().unwrap(), rig.repo.to_str().unwrap()]);
    let host = host_path(&rig, &path);
    rig.online("mbp");
    let secs = slow_secs();
    let agent = rig.fake.with_file_name("agent.pid");
    let dispatch = |card: i64| -> i64 {
        let r = rig.board(&["dispatch", &card.to_string(), "--host", "mbp", "--json"]);
        assert_eq!(r.code, 0, "{}{}", r.out, r.err);
        wait_until(&format!("#{card} 开始"), Duration::from_secs(15), || rig.show(card)["holder"] == "mbp/opus-5.5");
        r.json()["id"].as_i64().unwrap()
    };

    // 1. fetch 卡住：准备期间照常上报，派发不被结束；准备完 agent 起来（一直睡着）
    rig.mode("quiet");
    slow(&rig, "fetch", Some(secs));
    let beats = Beats::watch(&rig, "mbp");
    dispatch(1);
    wait_until("agent 起来了", Duration::from_secs(secs + 30), || agent.exists());
    let gap = beats.max_gap();
    assert!(gap < gap_limit(), "准备代码期间上报停了 {gap} 毫秒");
    let c = rig.show(1);
    assert!(!activity(&c).iter().any(|t| t.starts_with("派发结束")), "{:?}", activity(&c));
    // 停掉 #1，等它结束（会话位空出来）
    let ws = rig.workspace();
    let id1 = ws["dispatches"].as_array().unwrap().iter().find(|d| d["card"] == 1).unwrap()["id"].as_i64().unwrap();
    let cancel = |id: i64| {
        board_core::Store::open(&rig.s.db)
            .unwrap()
            .write(board_core::now_ms(), board_core::Origin::ui(None), |w| w.dispatch_cancel(id, &board_core::Actor::human(), "buglan").map(|_| ()))
            .unwrap()
    };
    cancel(id1);
    wait_until("#1 已停止", Duration::from_secs(30), || ended(&rig.show(1), "已停止"));
    std::fs::remove_file(&agent).unwrap();

    // 2. 准备期间有人停止：准备完不启动 agent，派发记为「已停止」，评论写是谁停的
    let id2 = dispatch(2);
    cancel(id2);
    wait_until("#2 已停止", Duration::from_secs(secs + 30), || ended(&rig.show(2), "已停止"));
    assert!(activity(&rig.show(2)).iter().any(|t| t.contains("buglan 停止了这次派发")), "{:?}", activity(&rig.show(2)));
    assert!(!agent.exists(), "准备期间被停止的派发不该启动 agent");

    // 3. 准备期间 board host 退出：等准备完再退出，不启动 agent，派发记为 board host 停止
    dispatch(3);
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("等 1 个派发准备完代码"), "{out}");
    // 第 2 步在本机输出里写了为什么没启动
    assert!(out.contains("准备代码期间buglan 请求停止，没有启动 agent"), "{out}");
    assert!(!agent.exists(), "退出时还在准备的派发不该启动 agent");
    wait_until("#3 结束", Duration::from_secs(10), || activity(&rig.show(3)).iter().any(|t| t.contains("board host（mbp）退出，停止了这次派发")));
}

/// 加入协作（default/main#803）：手动会话领着的卡，另外两个会话加入进来，各在自己的 worktree 里；停掉一个、另一个正常结束，
/// 卡片一直在持有者手里。停掉的那个留下的改动存到它自己的分支，不占这张卡接着做用的 `wip/<白板>/<ID>`
#[test]
fn two_sessions_join_a_held_card_and_leave_on_their_own() {
    let rig = Rig::new();
    assert_eq!(rig.board(&["new", "一"]).code, 0);
    let root = rig.repo.parent().unwrap().to_path_buf();
    let origin = root.join("origin.git");
    std::fs::create_dir(&origin).unwrap();
    git_in(&origin, &["init", "-q", "--bare", "-b", "main"]);
    git_in(&root, &["clone", "-q", origin.to_str().unwrap(), "up"]);
    let up = root.join("up");
    std::fs::write(up.join("AGENTS.md"), "v1\n").unwrap();
    git_in(&up, &["add", "."]);
    git_in(&up, &["commit", "-q", "-m", "v1"]);
    git_in(&up, &["push", "-q", "origin", "HEAD:main"]);
    git_in(&root, &["clone", "-q", origin.to_str().unwrap(), rig.repo.to_str().unwrap()]);
    let host = rig.host("mbp");
    rig.online("mbp");
    rig.set_host("mbp", serde_json::json!({ "max": 4 }));
    assert_eq!(rig.workspace()["hosts"][0]["join"], true, "新版 board host 会接协作邀请");
    let r = rig.board(&["claim", "1"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let held = |c: &Value| (c["column"].as_str().unwrap().to_string(), c["holder"].as_str().unwrap_or_default().to_string());
    assert_eq!(held(&rig.show(1)), ("doing".into(), "test/maker".into()));

    // 持有者自己邀请；第一个会在 worktree 里留下没提交的改动
    rig.mode("joiner");
    let leave = rig.fake.with_file_name("leave");
    std::fs::write(&leave, "协作者的草稿\n").unwrap();
    let invite = || {
        let r = rig.board(&["dispatch", "1", "--host", "mbp", "--agent", "claude", "--join", "--json"]);
        assert_eq!(r.code, 0, "{}{}", r.out, r.err);
        assert_eq!((r.json()["kind"].as_str(), r.json()["card"].as_i64()), (Some("join"), Some(1)));
        r.json()["id"].as_i64().unwrap()
    };
    let said = |n: usize| activity(&rig.show(1)).iter().filter(|t| t.ends_with(" 到了")).count() == n;
    let j1 = invite();
    wait_until("第一个协作者加入", Duration::from_secs(20), || said(1));
    std::fs::remove_file(&leave).unwrap();
    let j2 = invite();
    wait_until("第二个协作者加入", Duration::from_secs(20), || said(2));
    assert_eq!(held(&rig.show(1)), ("doing".into(), "test/maker".into()), "加入不领取、不移动");
    let local = std::fs::read_to_string(log_file(&rig.s.home, j1)).unwrap();
    assert!(local.contains("prompt: /board-skills 加入 default项目之中的main白板中的#1协作（board host 派发：BOARD_AS=mbp/opus-5.5，BOARD_HOST=mbp"), "{local}");
    assert!(local.contains("collaborate.md") && local.contains("停在刚拉下来的 origin/main 上"), "{local}");
    let second = std::fs::read_to_string(log_file(&rig.s.home, j2)).unwrap();
    assert!(second.contains("BOARD_AS=mbp/opus-5.5-1"), "各用各的名字：{second}");

    // 不写编号不会停到协作者；写了编号只停那一个
    let r = rig.board(&["dispatch", "1", "--cancel"]);
    assert!(r.code == 1 && r.err.contains(&format!("派发 {j1}")) && r.err.contains(&format!("派发 {j2}")), "{}{}", r.out, r.err);
    let r = rig.board(&["dispatch", "1", "--cancel", "--id", &j1.to_string()]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let over = |id: i64, words: &str| activity(&rig.show(1)).iter().any(|t| t.starts_with(words) && t.contains(&format!("派发 {id}，")));
    wait_until("第一个停下", Duration::from_secs(30), || over(j1, "协作结束：已停止"));
    let branch = format!("wip/main/1-join-{j1}");
    let c = rig.show(1);
    let texts = activity(&c);
    let note = texts.iter().find(|t| t.contains(&branch)).unwrap_or_else(|| panic!("{texts:?}"));
    assert!(!note.contains("未完成的改动："), "持有者的 board base 不能切到它那里：{note}");
    git_in(&up, &["fetch", "-q", "origin"]);
    let out = common::git_cmd(&up).args(["show", &format!("origin/{branch}:half.txt")]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "协作者的草稿\n");
    assert!(!common::git_cmd(&up).args(["rev-parse", "--verify", "-q", "origin/wip/main/1"]).output().unwrap().status.success());
    assert_eq!(held(&c), ("doing".into(), "test/maker".into()));
    assert!(!over(j2, "协作结束"), "另一个还在");

    // 另一个参与完，正常结束
    std::fs::write(rig.fake.with_file_name("go"), "").unwrap();
    wait_until("第二个结束", Duration::from_secs(20), || over(j2, "协作结束（"));
    let c = rig.show(1);
    assert_eq!(held(&c), ("doing".into(), "test/maker".into()));
    let list = rig.ui_get("/api/dispatches?board=default/main&card=1");
    let results: Vec<(i64, &str)> = list.as_array().unwrap().iter().map(|d| (d["id"].as_i64().unwrap(), d["result"].as_str().unwrap_or_default())).collect();
    assert_eq!(results, vec![(j2, "joined"), (j1, "stopped")]);
    // 持有者照常交审
    assert_eq!(rig.board(&["submit", "1", "--comment", "做完了", "--no-code"]).code, 0);
    assert_eq!(rig.show(1)["column"], "review");
    let (code, out) = stop(host);
    assert_eq!(code, 0, "{out}");
}
