//! `board wait`：等一张卡片的新留言（default/main#803 验收 2）。
//! wait 经 [`Proxy`] 连服务端：看得到它读过几次卡片（知道它已经等在那里，不靠 sleep 猜），也能随时断网。
//! 其他人的操作不经过代理。

mod common;
use board_core::{Actor, Cmd, Origin};
use common::*;
use serde_json::{json, Value};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const ME: &str = "claude/waiter";
const OTHER: &str = "codex/other";
const READ: &str = "GET /api/card?";
/// 等得到的事最多等多久
const LIMIT: Duration = Duration::from_secs(20);

struct Rig {
    s: Server,
    proxy: Proxy,
}

/// 后台跑着的 `board wait`；离开作用域时结束
struct Waiting(Child);

impl Drop for Waiting {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Waiting {
    fn running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
    /// 等它自己退出
    fn done(mut self) -> Run {
        until("board wait 返回", || !self.running());
        let (mut out, mut err) = (String::new(), String::new());
        use std::io::Read;
        self.0.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        self.0.stderr.take().unwrap().read_to_string(&mut err).unwrap();
        Run { code: self.0.wait().unwrap().code().unwrap_or(-1), out, err }
    }
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < LIMIT, "{what}：{LIMIT:?} 内没有发生");
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Rig {
    /// 起服务端、占好两个名字、OTHER 建好 #1
    fn new() -> Rig {
        let s = start();
        let proxy = Proxy::start(&s.url);
        assert_eq!(s.check(ME).code, 0);
        assert_eq!(s.run(OTHER, &["new", "一起做"]).code, 0);
        Rig { s, proxy }
    }

    fn wait_env(&self, args: &[&str], env: &[(&str, &str)]) -> Waiting {
        let mut c = Command::new(env!("CARGO_BIN_EXE_board"));
        isolate(&mut c, &self.s.home).arg("wait").args(args);
        c.env("BOARD_URL", &self.proxy.url).env("BOARD_TOKEN", &self.s.token).env("BOARD_AS", ME).env("BOARD", "default");
        c.env("BOARD_HEARTBEAT_INTERVAL", "0.3").envs(env.iter().copied());
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        Waiting(spawn(&mut c))
    }

    /// 起一个 wait，等它读过一次卡片（已经等在那里了）才返回
    fn waiting(&self, args: &[&str]) -> Waiting {
        let n = self.proxy.requests(READ);
        let mut w = self.wait_env(args, &[]);
        until("wait 读过卡片", || self.proxy.requests(READ) > n && self.proxy.answered() || !w.running());
        w
    }

    fn say(&self, who: &str, text: &str) -> i64 {
        let r = self.s.run(who, &["comment", "1", text, "--json"]);
        assert_eq!(r.code, 0, "{}{}", r.out, r.err);
        r.json()["comment_id"].as_i64().unwrap()
    }

    /// 不经过命令行的操作：界面上的人、系统
    fn exec(&self, who: Actor, cmd: Cmd) {
        let mut st = board_core::Store::open(&self.s.db).unwrap();
        st.write(board_core::now_ms(), Origin::ui(None), |w| {
            let b = w.resolve("default/main")?;
            w.exec(&b, &who, cmd)
        })
        .unwrap();
    }
    fn human(&self, cmd: Cmd) {
        self.exec(Actor::human(), cmd);
    }

    /// 现在的最大动态编号（和 wait 返回的 last 一样）
    fn last(&self) -> i64 {
        let v = self.s.run(OTHER, &["show", "1", "--json"]).json();
        v["activity"].as_array().unwrap().iter().map(|a| a["id"].as_i64().unwrap()).max().unwrap()
    }

    fn beat_at(&self, name: &str) -> i64 {
        board_core::Store::open(&self.s.db).unwrap().read(|r| r.agent(name)).unwrap().unwrap().beat_at
    }
}

fn texts(v: &Value) -> Vec<&str> {
    v["comments"].as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap()).collect()
}

/// 省略 --after：已有的留言（不含自己的、不含系统动态）马上返回，按编号升序；编号和 show、comment 返回的一致。
/// 系统发的评论（协作者掉线、保存了 wip）也返回
#[test]
fn starts_from_existing_comments() {
    let r = Rig::new();
    let first = r.say(OTHER, "方案 A");
    let mine = r.say(ME, "我看看");
    r.human(Cmd::Comment { id: 1, text: "用方案 B".into() });
    r.exec(Actor::system(), Cmd::Comment { id: 1, text: "协作中断".into() });
    let v = r.wait_env(&["1", "--json"], &[]).done().json();
    assert_eq!(texts(&v), ["方案 A", "用方案 B", "协作中断"]);
    let keys: Vec<_> = v.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys.len(), 6, "{keys:?}");
    let c = &v["comments"][0];
    assert_eq!((c["id"].as_i64(), &c["actor"], &c["actor_kind"]), (Some(first), &json!(OTHER), &json!("agent")));
    assert_eq!((&v["comments"][1]["actor_kind"], &v["comments"][2]["actor_kind"]), (&json!("human"), &json!("system")));
    assert_eq!((&v["changed"], &v["timeout"], &v["column"], &v["holder"]), (&json!(false), &json!(false), &json!("todo"), &Value::Null));
    assert_eq!(v["last"].as_i64(), Some(r.last()));
    // show 里同一条的编号一样，自己那条就是 comment 返回的
    let show = r.s.run(OTHER, &["show", "1", "--json"]).json();
    let id_of = |t: &str| show["activity"].as_array().unwrap().iter().find(|a| a["text"] == t).unwrap()["id"].as_i64();
    assert_eq!((id_of("方案 A"), id_of("我看看")), (Some(first), Some(mine)));
}

/// 别人留言 2 秒内返回，自己留言不唤醒；处理期间又来两条，带 last 接着等都拿得到，也不重复
#[test]
fn wakes_on_others_and_resumes_without_loss() {
    let r = Rig::new();
    let last = r.last().to_string();
    let mut w = r.waiting(&["1", "--after", &last, "--json"]);
    // 自己的留言：wait 收到推送、重读了卡片，但还在等
    let n = r.proxy.requests(READ);
    r.say(ME, "自言自语");
    until("自己留言后重读", || r.proxy.requests(READ) > n);
    assert!(w.running(), "自己留言不唤醒");
    // 别的卡片的事不用重读
    assert_eq!(r.s.run(OTHER, &["new", "无关"]).code, 0);
    let n = r.proxy.requests(READ);
    let at = Instant::now();
    r.say(OTHER, "第一条");
    let out = w.done();
    assert!(at.elapsed() < Duration::from_secs(2), "用了 {:?}", at.elapsed());
    assert_eq!(out.code, 0, "{}{}", out.out, out.err);
    let v = out.json();
    assert_eq!(texts(&v), ["第一条"]);
    assert_eq!(r.proxy.requests(READ), n + 1, "只为这一条重读了一次");

    // 处理期间：来了两条，自己也说了一句，编号夹在中间
    r.say(OTHER, "第二条");
    r.say(ME, "收到第一条");
    r.human(Cmd::Comment { id: 1, text: "第三条".into() });
    let last = v["last"].to_string();
    let v = r.wait_env(&["1", "--after", &last, "--json"], &[]).done().json();
    assert_eq!(texts(&v), ["第二条", "第三条"]);
    let last = v["last"].to_string();
    let v = r.wait_env(&["1", "--after", &last, "--timeout", "1", "--json"], &[]).done().json();
    assert_eq!((texts(&v), &v["timeout"]), (vec![], &json!(true)), "不重复");
}

/// 到时间没有新消息：退出码 0，timeout 为 true；参数不对、卡片不存在时报错
#[test]
fn times_out_and_rejects_bad_arguments() {
    let r = Rig::new();
    let last = r.last().to_string();
    let at = Instant::now();
    let out = r.wait_env(&["1", "--after", &last, "--timeout", "1", "--json"], &[]).done();
    assert!(at.elapsed() >= Duration::from_secs(1));
    assert_eq!(out.code, 0);
    assert_eq!(out.json(), json!({ "comments": [], "last": r.last(), "column": "todo", "holder": null, "changed": false, "timeout": true }));
    let out = r.wait_env(&["1", "--after", &last, "--timeout", "1"], &[]).done();
    assert_eq!((out.code, out.out), (0, format!("· #1 等了 1 秒，没有新消息\n状态：待办 (todo)  没人持有\n接着等：board wait 1 --after {last}\n")));

    for bad in [["--timeout", "0"], ["--timeout", "3601"], ["--timeout", "一会"], ["--timeout", "1.5"], ["--after", "-1"], ["--after", "x"]] {
        let out = r.wait_env(&["1", bad[0], bad[1], "--json"], &[]).done();
        assert_eq!((out.code, out.error_code().as_str()), (1, "USAGE"), "{bad:?}");
    }
    let out = r.wait_env(&["99", "--json"], &[]).done();
    assert_eq!((out.code, out.error_code().as_str()), (1, "NOT_FOUND"));
    // 等待中被删掉：不等到超时
    let w = r.waiting(&["1", "--after", &last, "--json"]);
    r.human(Cmd::Delete { id: 1 });
    assert_eq!(w.done().error_code(), "NOT_FOUND");
}

/// 状态、持有者变了马上返回；自己造成的不算；两次 wait 之间变过去又变回来的，带 --after 也发现得了
#[test]
fn returns_when_status_or_holder_changes() {
    let r = Rig::new();
    let last = r.last().to_string();
    let w = r.waiting(&["1", "--after", &last, "--json"]);
    assert_eq!(r.s.run(OTHER, &["claim", "1"]).code, 0);
    let v = w.done().json();
    assert_eq!((&v["changed"], &v["holder"], &v["column"], &v["timeout"]), (&json!(true), &json!(OTHER), &json!("doing"), &json!(false)));
    assert!(texts(&v).is_empty());

    // 没带 --after 的：以第一次读到的为准，之前的领取不算变化
    let w = r.waiting(&["1", "--json"]);
    assert_eq!(r.s.run(OTHER, &["beat", "1", "--final"]).code, 0);
    assert_eq!(r.s.run(OTHER, &["move", "1", "review"]).code, 0);
    let v = w.done().json();
    assert_eq!((&v["changed"], &v["holder"], &v["column"]), (&json!(true), &Value::Null, &json!("review")));

    // 空档里移走又移回来：状态看着没变，也算有变化
    let last = v["last"].to_string();
    let to = |c: &str| Cmd::Move { id: 1, column: c.into(), top: false, index: None, order: None, before: None, after: None };
    r.human(to("todo"));
    r.human(to("review"));
    let v = r.wait_env(&["1", "--after", &last, "--json"], &[]).done().json();
    assert_eq!((&v["changed"], &v["column"]), (&json!(true), &json!("review")));

    // 自己领取的、改标题这类不影响状态的都不算；人的强制释放算
    r.human(to("todo"));
    let last = r.last().to_string();
    r.human(Cmd::Edit { id: 1, title: Some("改个名".into()), body: None });
    assert_eq!(r.s.run(ME, &["claim", "1"]).code, 0);
    let v = r.wait_env(&["1", "--after", &last, "--timeout", "1", "--json"], &[]).done().json();
    assert_eq!((&v["changed"], &v["timeout"], &v["holder"]), (&json!(false), &json!(true), &json!(ME)));
    let last = v["last"].to_string();
    let w = r.waiting(&["1", "--after", &last]);
    r.human(Cmd::Release { id: 1 });
    let out = w.done().out;
    assert!(out.starts_with("✓ #1 状态或持有者有变化\n状态：待办 (todo)  没人持有\n"), "{out}");
}

/// 派发排队会把卡片移进锁定状态，取消又移回来，动态里只有派发的那一条：等待中也要马上返回
#[test]
fn returns_when_a_dispatch_moves_the_card() {
    let r = Rig::new();
    let host = |f: &dyn Fn(&mut board_core::W, &board_core::BoardRef)| {
        let mut st = board_core::Store::open(&r.s.db).unwrap();
        st.write(board_core::now_ms(), Origin::ui(None), |w| {
            let b = w.resolve("default/main")?;
            f(w, &b);
            Ok(())
        })
        .unwrap();
    };
    host(&|w, _| {
        let rep = json!({
            "name": "pc", "instance": "i", "workspace": { "path": "/tmp" },
            "agents": [{ "id": "claude", "name": "Claude Code", "found": true }],
        });
        w.host_beat(&serde_json::from_value(rep).unwrap(), None).unwrap();
    });
    let last = r.last().to_string();
    let w = r.waiting(&["1", "--after", &last, "--json"]);
    host(&|w, b| {
        w.dispatch_create(b, 1, "pc", Some("claude"), None, &Actor::human()).unwrap();
    });
    let v = w.done().json();
    assert_eq!((&v["changed"], &v["column"], &v["holder"]), (&json!(true), &json!("doing"), &Value::Null));
    let w = r.waiting(&["1", "--after", &v["last"].to_string(), "--json"]);
    host(&|w, b| {
        let id = w.card_dispatch_id(b, 1).unwrap();
        w.dispatch_cancel(id, &Actor::human(), "人").unwrap();
    });
    let v = w.done().json();
    assert_eq!((&v["changed"], &v["column"]), (&json!(true), &json!("todo")));
}

/// 服务端重启：等待中断开后自己重连，补上断开期间的留言
#[test]
fn reconnects_and_catches_up_after_server_restart() {
    let r = Rig::new();
    let last = r.last().to_string();
    let mut w = r.waiting(&["1", "--after", &last, "--json"]);
    let n = r.proxy.requests("GET /api/stream");
    r.proxy.down();
    r.say(OTHER, "断开时一");
    r.say(OTHER, "断开时二");
    assert!(w.running(), "断线不退出");
    r.proxy.up();
    let v = w.done().json();
    assert_eq!(texts(&v), ["断开时一", "断开时二"]);
    assert!(r.proxy.requests("GET /api/stream") > n, "重新订阅过");
}

/// 一开始就连不上、到时间还连不上：UNREACHABLE，不谎报没有新消息；令牌失效马上报错
#[test]
fn unreachable_and_refused_are_errors() {
    let r = Rig::new();
    let last = r.last().to_string();
    let w = r.waiting(&["1", "--after", &last, "--timeout", "2", "--json"]);
    r.proxy.down();
    let out = w.done();
    assert_eq!((out.code, out.error_code().as_str()), (1, "UNREACHABLE"), "{}", out.out);
    assert!(out.out.contains("不知道有没有新消息"), "{}", out.out);
    // 默认要等 540 秒的，第一次就连不上时马上报错
    let out = r.wait_env(&["1", "--json"], &[]).done();
    assert_eq!((out.code, out.error_code().as_str()), (1, "UNREACHABLE"));

    r.proxy.up();
    r.s.state.set_stream_check(Duration::from_millis(100));
    let w = r.waiting(&["1", "--after", &last, "--json"]);
    let st = board_core::Store::open(&r.s.db).unwrap();
    let id: i64 = st.conn().query_row("SELECT id FROM auth_tokens", [], |x| x.get(0)).unwrap();
    board_server::auth::revoke_token(st.conn(), id).unwrap();
    assert_eq!(w.done().error_code(), "INVALID_TOKEN");
}

/// 等待时的心跳：没有后台心跳时由 wait 发；名字已经离线的报错、不复活；别的会话的名字不替它发
#[test]
fn keeps_own_name_online_while_waiting() {
    let r = Rig::new();
    let last = r.last().to_string();
    let mut w = r.waiting(&["1", "--after", &last, "--json"]);
    let at = r.beat_at(ME);
    until("wait 替自己的名字发心跳", || r.beat_at(ME) > at);
    let at = r.beat_at(ME);
    until("一直在发", || r.beat_at(ME) > at);
    assert!(w.running());

    // 等待中名字离线了（被判定掉线）：下一次心跳被拒绝，报错退出，名字还是离线
    let st = board_core::Store::open(&r.s.db).unwrap();
    st.conn().execute("UPDATE agents SET off_at = ?1 WHERE name = ?2", rusqlite::params![board_core::now_ms(), ME]).unwrap();
    assert_eq!(w.done().error_code(), "NAME_OFFLINE");
    let at = r.beat_at(ME);
    // 一开始就离线的也一样
    assert_eq!(r.wait_env(&["1", "--after", &last, "--json"], &[]).done().error_code(), "NAME_OFFLINE");
    assert_eq!(r.beat_at(ME), at, "没有把离线的名字叫回来");

    // 另一个会话（另一个 agent 进程）用这个名字等：只读，不替它发心跳，提醒一句
    let agent = fake_agent();
    let pid = agent.id().to_string();
    let at = r.beat_at(OTHER);
    let v = r.wait_env(&["1", "--after", &last, "--timeout", "1", "--json"], &[("BOARD_AS", OTHER), ("BOARD_HEARTBEAT_PID", &pid)]).done().json();
    assert_eq!(v["timeout"], true);
    assert!(v["warning"].as_str().is_some_and(|w| w.contains(OTHER)), "{v}");
    assert_eq!(r.beat_at(OTHER), at);
}

/// 有后台心跳时名字由它维持，wait 不再另发；后台心跳中途没了就接过来
#[test]
fn leaves_beating_to_the_background_loop() {
    let r = Rig::new();
    let mut env = r.s.env();
    env.push(("BOARD_AS", ME.to_string()));
    env.push(("BOARD_HEARTBEAT_INTERVAL", "0.3".into()));
    let started = r.s.raw(&env, &["heartbeat", "start", "--json"]);
    assert_eq!(started.code, 0, "{}{}", started.out, started.err);
    let last = r.last().to_string();
    let mut w = r.waiting(&["1", "--after", &last, "--json"]);
    let at = r.beat_at(ME);
    until("名字一直在线", || r.beat_at(ME) > at + 1000);
    assert_eq!(r.proxy.requests("POST /api/agents/beat"), 0, "心跳都是后台循环发的（不经过代理）");
    assert!(w.running());
    // 强行结束后台循环
    let pid = started.json()["loop_pid"].as_u64().unwrap().to_string();
    let killed = if cfg!(windows) { Command::new("taskkill").args(["/F", "/PID", &pid]).output() } else { Command::new("kill").args(["-9", &pid]).output() };
    assert!(killed.unwrap().status.success());
    until("wait 接着发", || r.proxy.requests("POST /api/agents/beat") >= 2);
    r.say(OTHER, "好了");
    assert_eq!(texts(&w.done().json()), ["好了"]);
}
