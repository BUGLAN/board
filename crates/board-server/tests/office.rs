//! 白板「可视化」（default/main#775）用的只读接口：`GET /api/teams`、`GET /api/activity`，和状态的 `officeHidden` 开关。
//! 令牌不能读这两个接口、没登录被拒，在 auth.rs 的接口清单里。

mod common;

use board_server::auth::{self, Auth};
use common::{send, Res, Server, UI};
use serde_json::{json, Value};

fn ok(r: Res) -> Value {
    assert_eq!(r.status, 200, "{}", r.text);
    r.body
}

fn token(s: &Server) -> String {
    let store = board_core::Store::open(&s.db).unwrap();
    format!("Bearer {}", auth::create_token_for(store.conn(), "mbp", Some("mbp"), board_core::now_ms()).unwrap().1)
}

fn beat() -> Value {
    json!({
        "name": "mbp", "instance": "i1", "version": env!("CARGO_PKG_VERSION"), "teams": true,
        "agents": [{ "id": "claude", "name": "Claude Code", "version": "2.4.1", "found": true, "model": "sonnet", "effort": "high" }],
        "workspace": { "path": "/tmp" },
    })
}

#[test]
fn teams_are_readable_in_the_ui_without_the_controller_session() {
    let s = Server::start(Auth::Local);
    let bearer = token(&s);
    let a = [("authorization", bearer.as_str())];
    let post = |path: &str, body: Value| ok(send("POST", &format!("{}/api{path}", s.url), &a, Some(body)));
    let get = |path: &str, h: &[(&str, &str)]| send("GET", &format!("{}/api{path}", s.url), h, None);
    assert_eq!(ok(get("/teams", &[])), json!({ "teams": [] }));

    post("/hosts/mbp/beat", beat());
    ok(send("POST", &format!("{}/api/profiles", s.url), &[UI], Some(json!({ "name": "工作", "agent": "claude" }))));
    let team = post("/team", json!({ "op": "create", "name": "发布检查", "harness": "codex", "session": "controller-session-1", "host": "mbp", "project": "default" }));
    let cmd = |mut req: Value| {
        req["team"] = team["team"].clone();
        req["key"] = team["key"].clone();
        post("/team", req)
    };
    let member = cmd(json!({ "op": "spawn", "member": "小王", "profile": "工作", "host": "mbp" }));
    let task = cmd(json!({ "op": "assign", "member": "小王", "text": "检查发布说明" }));
    let job = ok(get("/hosts/mbp/work", &a))["teams"][0].clone();
    let key = post(&format!("/hosts/mbp/team/{}/begin", job["id"]), json!({ "instance": "i1" }))["key"].as_str().unwrap().to_string();
    let round = format!("Bearer {key}");
    ok(send("POST", &format!("{}/api/team/member", s.url), &[("authorization", &round)], Some(json!({ "op": "ask_controller", "text": "按哪个版本查？" }))));

    let r = get("/teams", &[]);
    let at = r.body["teams"][0]["messages"][0]["at"].clone();
    assert!(at.is_i64(), "{}", r.text);
    assert_eq!(r.body, json!({ "teams": [{
        "id": team["team"], "name": "发布检查", "harness": "codex", "host": "mbp", "project": "default",
        "members": [{
            "id": member["id"], "name": "小王", "hostId": 1, "host": "mbp", "agent": "claude", "profileName": "工作", "model": "sonnet", "effort": "high", "running": true,
            "task": { "id": task["task"], "version": 1, "state": "waiting", "text": "检查发布说明", "last": "检查发布说明", "card": null },
        }],
        "messages": [{ "id": 1, "member": member["id"], "task": task["task"], "version": 1, "kind": "question", "text": "按哪个版本查？", "at": at }],
    }] }));
    for private in ["controller-session-1", team["key"].as_str().unwrap(), key.as_str()] {
        assert!(!r.text.contains(private), "{}", r.text);
    }
    // 建队的令牌自己也不能从这里读，写也没有
    let r = get("/teams", &a);
    assert_eq!((r.status, r.code().as_str()), (401, "NOT_LOGGED_IN"));
    // 关闭后不再列出
    cmd(json!({ "op": "close" }));
    assert_eq!(ok(get("/teams", &[])), json!({ "teams": [] }));
}

#[test]
fn activity_lists_the_last_tool_call_of_running_dispatches() {
    let s = Server::start(Auth::Local);
    let post = |path: &str, body: Value| ok(send("POST", &format!("{}/api{path}", s.url), &[UI], Some(body)));
    let activity = || send("GET", &format!("{}/api/activity", s.url), &[], None);
    post("/hosts/mbp/beat", beat());
    let card = post("/cmd", json!({ "board": "default/main", "op": "new", "title": "一" }))["id"].clone();
    let id = post("/dispatches", json!({ "board": "default/main", "card": card, "host": "mbp", "agent": "claude" }))["id"].clone();
    post("/hosts/mbp/begin", json!({ "instance": "i1", "id": id }));
    assert_eq!(ok(activity()), json!({ "activity": [] }));
    post(&format!("/dispatches/{id}/events"), json!({ "events": [
        { "kind": "tool", "call": "1", "tool": "Bash", "args": "ls", "at": 1766300000000i64 },
        { "kind": "tool", "call": "2", "tool": "Read", "args": "src/x.rs", "at": 1766300001000i64 },
    ] }));
    let r = activity();
    assert_eq!(ok(r), json!({ "activity": [{ "dispatch": id, "session": id, "tool": "Read", "args": "src/x.rs", "at": 1766300001000i64 }] }));
    let bearer = token(&s);
    let r = send("GET", &format!("{}/api/activity", s.url), &[("authorization", &bearer)], None);
    assert_eq!((r.status, r.code().as_str()), (401, "NOT_LOGGED_IN"));
}

#[test]
fn office_hidden_is_set_through_the_status_patch() {
    let s = Server::start(Auth::Local);
    let board = || ok(send("GET", &format!("{}/api/board?path=default/main", s.url), &[], None));
    let hidden = |b: &Value| b["statuses"].as_array().unwrap().iter().filter(|x| x["officeHidden"] == true).map(|x| x["key"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let before = board();
    assert!(hidden(&before).is_empty());
    ok(send("PATCH", &format!("{}/api/flow/default/main/done", s.url), &[UI], Some(json!({ "officeHidden": true }))));
    let after = board();
    assert_eq!(hidden(&after), ["done"]);
    assert!(after["rev"].as_i64() > before["rev"].as_i64(), "快照变了，实时推送跟着 rev 走");
}
