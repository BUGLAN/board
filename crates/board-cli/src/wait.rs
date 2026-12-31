//! `board wait <ID> [--after <编号>] [--timeout <秒>]`：等这张卡片的新留言（default/main#803）。只读，不用持有卡片。
//!
//! - 返回编号大于 after 的、不是自己发的评论（别的 agent、人；系统发的也算：协作者掉线、保存了 wip 都是系统评论），以及同一次读取里的 `last`（最大的动态编号，含系统动态和自己的）、
//!   状态、持有者。下次带上 `--after <last>`：自己发言、处理花了多久、断过线都不会漏，也不会重复。
//! - 状态或持有者有变化也马上返回（`changed`），按系统动态认，所以两次 wait 之间发生的、变过去又变回来的也算；
//!   自己造成的不算。没带 `--after` 时从第一次读到的样子算起。派发排队、取消也会移动卡片，但只记成派发的动态：
//!   等待期间再和第一次读到的样子比一下。
//! - 先订阅 `GET /api/stream`、再读卡片，之后只在推送里有这张卡的事时重读，不轮询。断线后重连、补读。
//!   到时间时总要再读一次：读到了才能说「没有新消息」（`timeout`），连不上就是 `UNREACHABLE`。
//! - 等待期间名字要在线：board host 启动的会话由 host 发心跳，手动会话有后台心跳进程；都没有、而名字是这个会话自己
//!   check 的，由这里发（见 [`heartbeat::beat_unattended`]）。
//! - board host 启动的会话（派发、机器对话）等待时没有任何输出：一直更新等待标记（[`Mark`]），host 据此不当它卡住。

use crate::args::Args;
use crate::backend::{env, Backend, Remote, View};
use crate::card::{render, Ctx};
use crate::output::{activity_json, Output, Paint};
use crate::heartbeat;
use board_core::*;
use serde_json::{json, Value};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// 默认等多久：比 agent 常见的工具超时（10 分钟）短一截
const DEFAULT_SECS: u64 = 540;
const MAX_SECS: u64 = 3600;
/// 断线后多久重连、重读一次：从第一个开始翻倍，最多到第二个
const RETRY: (Duration, Duration) = (Duration::from_millis(500), Duration::from_secs(5));
/// 会改变卡片状态或持有者的动态：移动、领取、释放（含删掉时）、心跳中断、领取或结束心跳后超时、从回收站恢复
const PLACED: [&str; 6] = ["move", "claim", "release", "lost", "timeout", "restore"];

/// 后台线程（订阅、心跳）告诉主循环的事
enum Push {
    /// 订阅上了（第一次、每次重连）：之前可能漏了推送，要重读
    Connected,
    /// 一条推送
    Data(String),
    /// 断开了、连不上，或者被服务端拒绝（令牌失效、名字离线）
    Down(BoardError),
}

/// 等什么
struct Want<'a> {
    id: i64,
    /// 自己的名字
    name: &'a str,
    after: i64,
    timeout: Duration,
    /// 多久更新一次等待标记
    every: Duration,
}

struct Found {
    comments: Vec<Activity>,
    last: i64,
    changed: bool,
    timeout: bool,
    card: Card,
    view: View,
}

pub(crate) fn run(c: &Ctx) -> Result<Output> {
    let Ctx { a, sub, json, p, raw, name, origin, .. } = *c;
    let id = a.id(sub)?;
    let (after, secs) = (after_arg(a)?, timeout_arg(a)?);
    let mut be = Backend::open_host()?;
    let (tx, rx) = channel();
    keep_online(&mut be, name, tx.clone())?;
    let remote = be.remote().clone();
    std::thread::spawn(move || subscribe(&remote, &tx));
    let mut mark = Mark::of_session();
    let want = Want { id, name, after, timeout: Duration::from_secs(secs), every: heartbeat::interval() };
    let read = || {
        let d = be.card(raw, id)?;
        let v = be.view(raw, &d, false)?;
        Ok((d.detail, v))
    };
    let f = watch(&want, &rx, read, || mark.touch())?;
    if json {
        let mut out = json!({
            "comments": f.comments.iter().map(activity_json).collect::<Vec<_>>(),
            "last": f.last,
            "column": f.card.column,
            "holder": f.card.holder,
            "changed": f.changed,
            "timeout": f.timeout,
        });
        if let Some(w) = mark.failed {
            out["warning"] = json!(w);
        }
        return Ok(Output::Json(out));
    }
    if let Some(w) = mark.failed {
        let pe = Paint { on: std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none() };
        eprintln!("{} {w}", pe.yellow("!"));
    }
    Ok(Output::Text(render(&f.view, origin, p, |fmt| {
        let mut what = vec![];
        if !f.comments.is_empty() {
            what.push(format!("{} 条新评论", f.comments.len()));
        }
        if f.changed {
            what.push("状态或持有者有变化".to_string());
        }
        let head = if f.timeout { format!("等了 {secs} 秒，没有新消息") } else { what.join("，") };
        let sign = if f.timeout { p.dim("·") } else { p.green("✓") };
        let col = &f.card.column;
        format!(
            "{sign} {} {head}\n{}{}{} {}{}\n{}\n",
            p.cyan(&format!("#{id}")),
            fmt.activities(&f.comments),
            p.dim("状态："),
            fmt.flow.name(col),
            fmt.col(col, &format!("({col})")),
            match &f.card.holder {
                Some(h) => format!("  {}{}", p.dim("持有者："), p.yellow(h)),
                None => p.dim("  没人持有"),
            },
            p.dim(&format!("接着等：board wait {id} --after {}", f.last)),
        )
    })))
}

fn after_arg(a: &Args) -> Result<i64> {
    let Some(v) = a.value("--after") else { return Ok(0) };
    v.trim().parse().ok().filter(|n| *n >= 0).ok_or_else(|| {
        BoardError::usage(format!("board wait 的 --after 需要是动态的编号（上一次返回的 last，或 board show --json 里的 id），不是「{v}」"))
    })
}

fn timeout_arg(a: &Args) -> Result<u64> {
    let Some(v) = a.value("--timeout") else { return Ok(DEFAULT_SECS) };
    v.trim()
        .parse()
        .ok()
        .filter(|n| (1..=MAX_SECS).contains(n))
        .ok_or_else(|| BoardError::usage(format!("board wait 的 --timeout 需要是 1 到 {MAX_SECS} 的整数（秒），不是「{v}」")))
}

/* ------------------------------ 等 ------------------------------ */

/// 主循环：收到和这张卡有关的推送就 `read`，有新消息就返回。`tick` 每 `every` 调一次（更新等待标记）——
/// 放在这个循环里而不是另起线程：循环卡住了标记就跟着停
fn watch(w: &Want, rx: &Receiver<Push>, mut read: impl FnMut() -> Result<(CardDetail, View)>, mut tick: impl FnMut()) -> Result<Found> {
    let deadline = Instant::now() + w.timeout;
    // 从哪个编号之后算「有变化」：没带 --after 时是第一次读到的最大编号
    let mut since = (w.after > 0).then_some(w.after);
    // 第一次读到时的状态和持有者
    let mut base: Option<Place> = None;
    // 白板的规范路径（推送里写的是它）；读到过卡片才有
    let mut path: Option<String> = None;
    // 什么时候（重）读卡片；没有要读的时为空
    let mut due: Option<Instant> = None;
    let mut pause = RETRY.0;
    let mut next = Instant::now();
    loop {
        let now = Instant::now();
        if now >= next {
            tick();
            next = now + w.every;
        }
        if now >= deadline {
            break;
        }
        if due.is_some_and(|t| t <= now) {
            match read() {
                Ok((d, v)) => {
                    due = None;
                    pause = RETRY.0;
                    path = Some(v.path.clone());
                    let f = look(w, d, v, &mut since, &mut base);
                    if f.changed || !f.comments.is_empty() {
                        return Ok(f);
                    }
                }
                // 服务端正在重启：过一会儿再读。第一次就读不到时直接报错
                Err(e) if e.code == ErrorCode::Unreachable && path.is_some() => {
                    due = Some(Instant::now() + pause);
                    pause = (pause * 2).min(RETRY.1);
                }
                Err(e) => return Err(e),
            }
            continue;
        }
        let until = due.unwrap_or(deadline).min(deadline).min(next);
        let first = match rx.recv_timeout(until.saturating_duration_since(now)) {
            Ok(x) => x,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err(BoardError::new(ErrorCode::Internal, "订阅实时推送的线程退出了")),
        };
        for x in std::iter::once(first).chain(rx.try_iter()) {
            match x {
                Push::Connected => due = Some(Instant::now()),
                Push::Data(s) => {
                    if path.as_ref().is_none_or(|p| concerns(&s, p, w.id)) {
                        due.get_or_insert(Instant::now());
                    }
                }
                // 等待中断线：订阅的线程自己重连，连上后补读
                Push::Down(e) if e.code == ErrorCode::Unreachable && path.is_some() => {}
                Push::Down(e) => return Err(e),
            }
        }
    }
    let (d, v) = read().map_err(|e| match e.code {
        ErrorCode::Unreachable => BoardError::new(
            e.code,
            format!("等了 {} 秒，到时间时连不上服务端（{}）：不知道有没有新消息，能连上后带原来的 --after 接着等", w.timeout.as_secs(), e.message),
        ),
        _ => e,
    })?;
    let mut f = look(w, d, v, &mut since, &mut base);
    f.timeout = !f.changed && f.comments.is_empty();
    Ok(f)
}

/// 卡片的状态和持有者
type Place = (String, Option<String>);

/// 从一次读取里找新消息
fn look(w: &Want, d: CardDetail, view: View, since: &mut Option<i64>, base: &mut Option<Place>) -> Found {
    // 不小于 after：那一条可能已经被人删了
    let last = d.activity.iter().map(|a| a.id).max().unwrap_or(0).max(w.after);
    let since = *since.get_or_insert(last);
    let mine = |a: &Activity| a.actor.is_agent() && a.actor.name == w.name;
    let placed = |own: bool| d.activity.iter().any(|a| a.id > since && PLACED.contains(&a.action.as_str()) && mine(a) == own);
    let place = (d.card.column.clone(), d.card.holder.clone());
    let changed = placed(false) || (*base.get_or_insert_with(|| place.clone()) != place && !placed(true));
    let mut comments: Vec<Activity> =
        d.activity.into_iter().filter(|a| a.id > w.after && a.kind == "comment" && !mine(a)).collect();
    comments.sort_by_key(|a| a.id);
    Found { comments, last, changed, timeout: false, card: d.card, view }
}

/// 这条推送要不要重读卡片：里面有这张卡的事件（评论、移动、领取都有）。别人的心跳、别的卡片、机器上报都很频繁，不用管；
/// 认不出来的、说「落后太多」的、删过白板的都重读
fn concerns(push: &str, path: &str, id: i64) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(push) else { return true };
    let Some(events) = v["events"].as_array() else { return true };
    v["rev"] == -1 || v.get("boards").is_some_and(Value::is_null) || events.iter().any(|e| e["board"] == path && e["cardId"] == id)
}

/// 订阅实时推送，断了就重连；服务端明确拒绝（令牌失效）时说一声就结束
fn subscribe(remote: &Remote, tx: &Sender<Push>) {
    let mut pause = RETRY.0;
    loop {
        let mut connected = false;
        let r = remote.stream(|data| {
            // 第一条是订阅之后马上发来的当前版本
            let _ = tx.send(if connected { Push::Data(data.to_string()) } else { Push::Connected });
            connected = true;
        });
        let e = r.err().unwrap_or_else(|| BoardError::new(ErrorCode::Unreachable, "实时推送断开"));
        let refused = e.code != ErrorCode::Unreachable;
        if tx.send(Push::Down(e)).is_err() || refused {
            return;
        }
        if connected {
            pause = RETRY.0;
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(RETRY.1);
    }
}

/// 等待期间没有别人替这个名字发心跳时由这里发。名字已经离线、被别的会话占了：直接报错，不悄悄等下去
fn keep_online(be: &mut Backend, name: &str, tx: Sender<Push>) -> Result<()> {
    if env("BOARD_HOST").is_some() {
        return Ok(());
    }
    heartbeat::beat_unattended(be, name)?;
    let (mut be, name) = (be.fresh(), name.to_string());
    std::thread::spawn(move || loop {
        std::thread::sleep(heartbeat::interval());
        match heartbeat::beat_unattended(&mut be, &name) {
            Err(e) if e.code != ErrorCode::Unreachable => {
                let _ = tx.send(Push::Down(e));
                return;
            }
            _ => {}
        }
    });
    Ok(())
}

/* ------------------------------ 等待标记 ------------------------------ */

/// 一次派发的等待标记：和它的配置文件（`BOARD_CONFIG`）放在一起，叫 `<派发 ID>.wait`
pub(crate) fn mark_file(conf: &Path) -> PathBuf {
    conf.with_extension("wait")
}

/// 机器对话的等待标记放在哪：对话不带派发的那些变量（连 `BOARD_HOST`、`BOARD_CONFIG` 都没有），单独告诉它
pub(crate) const MARK_ENV: &str = "BOARD_WAIT_MARK";

/// board host 看等待标记：内容和上一次看到的（`seen`）不一样就是还在等
pub(crate) fn mark_moved(file: &Path, seen: &mut Option<String>) -> bool {
    let mark = std::fs::read_to_string(file).ok();
    let moved = mark.is_some() && mark != *seen;
    if moved {
        *seen = mark;
    }
    moved
}

/// board host 启动的会话：等待期间每次都给标记写上不一样的内容。host 看到内容变了就算有动静，不比较时间
/// （WSL 和 Windows 的时钟可能对不上）；wait 被结束后内容不再变，「没输出多久算卡住」就从那时算起
struct Mark {
    file: Option<PathBuf>,
    n: u64,
    /// 写不进去的原因：等得比「没输出多久算卡住」还久时会被 host 停掉，要让人知道
    failed: Option<String>,
}

impl Mark {
    fn of_session() -> Mark {
        let dispatch = env("BOARD_HOST").and(env("BOARD_CONFIG")).map(|c| mark_file(&PathBuf::from(c)));
        let file = dispatch.or_else(|| env(MARK_ENV).map(PathBuf::from));
        Mark { file, n: 0, failed: None }
    }

    fn touch(&mut self) {
        let Some(f) = &self.file else { return };
        self.n += 1;
        self.failed = std::fs::write(f, format!("{} {}\n", std::process::id(), self.n))
            .err()
            .map(|e| format!("写不了等待标记 {}（{e}）：等得比「没输出多久算卡住」久时，board host 会把这个会话当成卡住停掉", f.display()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    #[test]
    fn only_pushes_about_the_card_matter() {
        let push = |v: Value| concerns(&v.to_string(), "p/main", 7);
        let ev = |board: &str, card: i64| json!({ "rev": 5, "events": [{ "board": board, "cardId": card }], "boards": [board] });
        assert!(push(ev("p/main", 7)));
        assert!(!push(ev("p/main", 8)), "同一块白板的别的卡片");
        assert!(!push(ev("p/other", 7)), "别的白板的同号卡片");
        assert!(!push(json!({ "rev": 5, "events": [], "hosts": 3, "boards": [] })), "机器上报");
        // 拿不准的都重读
        assert!(push(json!({ "rev": -1, "events": [] })), "落后太多，中间的推送丢了");
        assert!(push(json!({ "rev": 5, "events": [], "boards": null })), "删过白板");
        assert!(push(json!({ "rev": 5 })));
        assert!(concerns("不是 JSON", "p/main", 7));
    }

    /// 首次订阅的空档：先订阅、再读卡片；读的结果还在路上时来的留言，靠推送再读一次拿到。
    /// 假服务端把顺序写死：第一次读卡片的返回里没有留言，推送在这个返回发出之前就到
    #[test]
    fn subscribes_before_reading_so_nothing_slips_between() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let log = Arc::new(Mutex::new(vec![]));
        let seen = log.clone();
        std::thread::spawn(move || {
            let mut stream: Option<TcpStream> = None;
            for c in l.incoming() {
                let mut c = c.unwrap();
                let mut head = String::new();
                let mut r = BufReader::new(c.try_clone().unwrap());
                while !head.ends_with("\r\n\r\n") {
                    assert!(r.read_line(&mut head).unwrap() > 0);
                }
                let path = head.split_whitespace().nth(1).unwrap().to_string();
                let first = !seen.lock().unwrap().contains(&path);
                seen.lock().unwrap().push(path.clone());
                if path == "/api/stream" {
                    write!(c, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\ndata: {{\"rev\":1,\"events\":[]}}\n\n").unwrap();
                    stream = Some(c);
                    continue;
                }
                let mut body = json!({
                    "id": 7, "column": "todo", "title": "", "body": "", "labels": [], "workMs": 0, "runs": 0, "runsLost": 0, "comments": 0, "createdAt": 1, "updatedAt": 1, "createdBy": { "kind": "human", "name": "" },
                    "activity": [], "board": { "path": "p/main", "now": 1, "statuses": [] },
                });
                if first {
                    write!(stream.as_mut().unwrap(), "data: {}\n\n", json!({ "rev": 2, "events": [{ "board": "p/main", "cardId": 7 }] })).unwrap();
                } else {
                    body["activity"] = json!([{ "id": 9, "at": 1, "actor": { "kind": "agent", "name": "b" }, "kind": "comment", "action": "comment", "text": "赶上了" }]);
                }
                let body = body.to_string();
                write!(c, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let remote = Remote::new(&url, "t").unwrap();
        let (tx, rx) = channel();
        let r = remote.clone();
        std::thread::spawn(move || subscribe(&r, &tx));
        let want = Want { id: 7, name: "a", after: 0, timeout: Duration::from_secs(20), every: Duration::from_secs(10) };
        let read = || {
            let d: CardResp = remote.get("/api/card", &[])?;
            let b = d.board.unwrap();
            Ok((d.detail, View { path: b.path, flow: Flow(b.statuses), repo: b.repo, branch: b.branch, labels: b.labels, now: b.now }))
        };
        let f = watch(&want, &rx, read, || {}).unwrap();
        assert_eq!((f.comments[0].text.as_str(), f.last, f.timeout), ("赶上了", 9, false));
        assert_eq!(*log.lock().unwrap(), ["/api/stream", "/api/card", "/api/card"]);
    }
}
