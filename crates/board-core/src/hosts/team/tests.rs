use super::*;
use crate::Store;

const NOW: i64 = 1_700_000_000_000;
const OWNER: i64 = 90;
const MACHINE: i64 = 11;
const OTHER_MACHINE: i64 = 12;
const TEAM_KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const ROUND_KEY: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const NEXT_KEY: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

fn fixture() -> Store {
    let mut s = Store::open_in_memory().unwrap();
    s.ensure_default(NOW).unwrap();
    beat(&mut s, "pc", "process", MACHINE);
    beat(&mut s, "desk", "process2", OTHER_MACHINE);
    s.write(NOW, Origin::system(), |w| {
        w.profile_put(&Profile { name: "工作".into(), agent: "claude".into(), ..Default::default() }, "test")?;
        Ok(())
    }).unwrap();
    s
}

fn beat(s: &mut Store, name: &str, instance: &str, token: i64) {
    s.write(NOW, Origin::cli(), |w| {
        w.host_beat(&HostReport {
            name: name.into(), instance: instance.into(), resume: Some("process".into()), teams: true,
            agents: vec![HostAgent { id: "claude".into(), name: "Claude Code".into(), found: true, ..Default::default() }],
            workspace: Some(HostWorkspace { path: "/tmp/work".into(), ..Default::default() }),
            ..Default::default()
        }, Some(token))
    }).unwrap();
}

fn create(s: &mut Store, project: Option<&str>) -> i64 {
    let team = s.write(NOW, Origin::cli(), |w| w.team_command(OWNER, &json!({
        "op": "create", "name": "测试", "harness": "codex", "session": "thread", "host": "pc", "project": project,
    }), TEAM_KEY)).unwrap();
    assert_eq!(team["key"], TEAM_KEY);
    team["team"].as_i64().unwrap()
}

fn command(s: &mut Store, team: i64, mut req: Value) -> Value {
    req["key"] = json!(TEAM_KEY);
    req["team"] = json!(team);
    s.write(NOW, Origin::cli(), |w| w.team_command(OWNER, &req, "")).unwrap()
}

fn spawn(s: &mut Store, team: i64, member: &str, host: &str, code: bool) {
    command(s, team, json!({ "op": "spawn", "member": member, "profile": "工作", "host": host, "code": code }));
}

fn work(s: &Store, host: &str) -> Vec<TeamJob> {
    s.read(|r| Ok(r.host_work(host, NOW)?.teams)).unwrap()
}

fn begin(s: &mut Store, job: &TeamJob, key: &str) -> Result<()> {
    s.write(NOW, Origin::cli(), |w| w.team_begin("pc", "process", MACHINE, job.id, key))
}

fn member(s: &mut Store, key: &str, op: &str, text: &str) -> Result<Value> {
    s.write(NOW, Origin::cli(), |w| w.team_member(key, op, text))
}

fn report(s: &mut Store, job: &TeamJob, rep: &TeamReport) {
    s.write(NOW, Origin::cli(), |w| w.team_report("pc", "process", MACHINE, job.id, rep)).unwrap();
}

fn results(s: &mut Store, team: i64, task: &Value) -> Value {
    command(s, team, json!({ "op": "result", "task": task["task"] }))
}

#[test]
fn notification_waits_for_the_complete_report_and_accepts_only_the_current_version() {
    let mut s = fixture();
    let team = create(&mut s, Some("default"));
    spawn(&mut s, team, "worker", "pc", true);
    let task = command(&mut s, team, json!({ "op": "assign", "member": "worker", "text": "检查项目" }));
    let job = work(&s, "pc").remove(0);
    assert!(job.code);
    assert_eq!(job.chat.cwd.as_deref(), Some("/tmp/work/default"));
    assert_eq!(job.chat.prompts[0].text, "检查项目");
    begin(&mut s, &job, ROUND_KEY).unwrap();
    member(&mut s, ROUND_KEY, "report", "检查完成").unwrap();
    assert_eq!(results(&mut s, team, &task)["state"], "running");
    assert_eq!(command(&mut s, team, json!({ "op": "poll" }))["messages"], json!([]));
    let rep = TeamReport {
        idle: Some("end_turn".into()), acp: Some("worker-session".into()), cwd: Some("/tmp/team-worktree".into()),
        output: "完整结果
最后一段".into(), lines: vec!["最后一行".into()], ..Default::default()
    };
    report(&mut s, &job, &rep);
    report(&mut s, &job, &rep);
    let complete = results(&mut s, team, &task);
    assert_eq!(complete["state"], "review");
    assert_eq!(complete["rounds"][0]["output"], "完整结果
最后一段");
    assert_eq!(complete["rounds"][0]["lines"][0], "最后一行");
    assert_eq!(complete["rounds"][0]["late"], Value::Null);
    let inbox = command(&mut s, team, json!({ "op": "poll" }));
    assert_eq!(inbox["messages"].as_array().unwrap().len(), 1);
    assert_eq!(inbox["messages"][0]["kind"], "report");
    assert_eq!(inbox["messages"][0]["text"], "检查完成");
    assert_eq!(inbox["messages"][0]["state"], "delivering");
    assert_eq!(command(&mut s, team, json!({ "op": "poll" }))["messages"], json!([]));
    let ids = json!([inbox["messages"][0]["id"]]);
    assert_eq!(command(&mut s, team, json!({ "op": "delivered", "ids": ids, "state": "submitted" }))["updated"], 1);
    assert_eq!(command(&mut s, team, json!({ "op": "inbox" }))["messages"][0]["state"], "submitted");
    assert_eq!(command(&mut s, team, json!({ "op": "ack", "ids": ids }))["updated"], 1);
    assert_eq!(command(&mut s, team, json!({ "op": "inbox" }))["messages"], json!([]));

    let followup = command(&mut s, team, json!({ "op": "send", "member": "worker", "text": "需要返工" }));
    assert_eq!(followup, json!({ "task": task["task"], "version": 2 }));
    let next = work(&s, "pc").remove(0);
    assert_eq!(next.chat.acp.as_deref(), Some("worker-session"));
    assert_eq!(next.chat.cwd.as_deref(), Some("/tmp/team-worktree"));
    assert_eq!(next.version, 2);
    let accept = s.write(NOW, Origin::cli(), |w| w.team_command(OWNER, &json!({
        "op": "accept", "team": team, "key": TEAM_KEY, "task": task["task"]
    }), ""));
    assert_eq!(accept.unwrap_err().code, ErrorCode::Usage);
    begin(&mut s, &next, NEXT_KEY).unwrap();
    member(&mut s, NEXT_KEY, "report", "已返工").unwrap();
    report(&mut s, &next, &rep);
    assert_eq!(command(&mut s, team, json!({ "op": "accept", "task": task["task"] }))["state"], "done");
}

#[test]
fn old_results_are_kept_without_affecting_a_queued_followup_or_cancellation() {
    let mut s = fixture();
    let team = create(&mut s, None);
    spawn(&mut s, team, "worker", "pc", false);
    let task = command(&mut s, team, json!({ "op": "assign", "member": "worker", "text": "检查系统" }));
    let first = work(&s, "pc").remove(0);
    begin(&mut s, &first, ROUND_KEY).unwrap();
    member(&mut s, ROUND_KEY, "ask_controller", "用哪个环境？").unwrap();
    assert_eq!(command(&mut s, team, json!({ "op": "inbox" }))["messages"][0]["kind"], "question");
    command(&mut s, team, json!({ "op": "send", "member": "worker", "text": "只用默认环境" }));
    let queued = work(&s, "pc");
    assert_eq!(queued.len(), 1);
    assert!(queued[0].running);
    member(&mut s, ROUND_KEY, "report", "旧结果").unwrap();
    report(&mut s, &first, &TeamReport { idle: Some("end_turn".into()), output: "旧输出".into(), ..Default::default() });
    let view = results(&mut s, team, &task);
    assert_eq!(view["state"], "queued");
    assert_eq!(view["rounds"][0]["output"], "旧输出");
    assert_eq!(view["rounds"][0]["report"], "旧结果");
    assert_eq!(command(&mut s, team, json!({ "op": "poll" }))["messages"], json!([]));

    let next = work(&s, "pc").remove(0);
    begin(&mut s, &next, NEXT_KEY).unwrap();
    command(&mut s, team, json!({ "op": "stop", "member": "worker" }));
    assert!(work(&s, "pc")[0].chat.cancel > 0);
    assert_eq!(member(&mut s, NEXT_KEY, "send_message", "晚了").unwrap_err().code, ErrorCode::NotLoggedIn);
    report(&mut s, &next, &TeamReport { idle: Some("end_turn".into()), output: "停止后收到的输出".into(), ..Default::default() });
    let view = results(&mut s, team, &task);
    assert_eq!(view["state"], "canceled");
    assert_eq!(view["rounds"][1]["output"], "停止后收到的输出");
    assert!(work(&s, "pc").is_empty());
}

#[test]
fn team_credentials_are_scoped_and_team_rounds_share_dispatch_slots() {
    let mut s = fixture();
    let team = create(&mut s, None);
    spawn(&mut s, team, "worker", "pc", false);
    command(&mut s, team, json!({ "op": "assign", "member": "worker", "text": "测试" }));
    let job = work(&s, "pc").remove(0);
    let other = s.write(NOW, Origin::cli(), |w| w.team_command(OWNER + 1, &json!({ "op": "status", "key": TEAM_KEY, "team": team }), ""));
    assert_eq!(other.unwrap_err().code, ErrorCode::NotFound);
    let wrong_host = s.write(NOW, Origin::cli(), |w| w.team_begin("desk", "process2", OTHER_MACHINE, job.id, ROUND_KEY));
    assert_eq!(wrong_host.unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(member(&mut s, TEAM_KEY, "report", "伪造完成").unwrap_err().code, ErrorCode::NotLoggedIn);
    begin(&mut s, &job, ROUND_KEY).unwrap();
    assert_eq!(begin(&mut s, &job, NEXT_KEY).unwrap_err().code, ErrorCode::Usage);
    assert_eq!(member(&mut s, ROUND_KEY, "assign", "越权").unwrap_err().code, ErrorCode::Usage);

    let d = s.write(NOW, Origin::ui(None), |w| {
        let board = w.resolve("default/main")?;
        let card = w.exec(&board, &Actor::human(), Cmd::New {
            title: "正常派发".into(), body: None, column: None, top: false, labels: vec![], from: None,
        })?.card.id;
        w.dispatch_create(&board, card, "pc", Some("claude"), None, &Actor::human())
    }).unwrap();
    let run = |w: &mut W<'_>| w.dispatch_begin("pc", "process", d.id, Some(MACHINE));
    assert!(s.write(NOW, Origin::cli(), run).unwrap_err().message.contains("没有空位"));
    report(&mut s, &job, &TeamReport { idle: Some("end_turn".into()), ..Default::default() });
    assert_eq!(s.write(NOW, Origin::cli(), run).unwrap().id, d.id);
}

#[test]
fn restart_retires_only_the_old_round_and_allows_late_reports_for_history() {
    let mut s = fixture();
    let team = create(&mut s, None);
    spawn(&mut s, team, "worker", "pc", false);
    let task = command(&mut s, team, json!({ "op": "assign", "member": "worker", "text": "检查系统" }));
    let job = work(&s, "pc").remove(0);
    begin(&mut s, &job, ROUND_KEY).unwrap();
    beat(&mut s, "pc", "new-process", MACHINE);
    assert!(work(&s, "pc").is_empty());
    let before = results(&mut s, team, &task);
    assert_eq!(before["state"], "failed");
    assert_eq!(command(&mut s, team, json!({ "op": "inbox" }))["messages"][0]["kind"], "failed");
    assert_eq!(member(&mut s, ROUND_KEY, "report", "无效").unwrap_err().code, ErrorCode::NotLoggedIn);

    s.write(NOW, Origin::cli(), |w| w.team_report("pc", "new-process", MACHINE, job.id, &TeamReport {
        idle: Some("end_turn".into()), output: "迟到结果".into(), ..Default::default()
    })).unwrap();
    let after = results(&mut s, team, &task);
    assert_eq!(after["state"], "failed");
    assert_eq!(after["rounds"][0]["late"]["output"], "迟到结果");
    assert_eq!(command(&mut s, team, json!({ "op": "inbox" }))["messages"].as_array().unwrap().len(), 1);
}

#[test]
fn polling_recovers_unsubmitted_batches_without_resending_uncertain_notifications() {
    let mut s = fixture();
    let team = create(&mut s, None);
    spawn(&mut s, team, "worker", "pc", false);
    command(&mut s, team, json!({ "op": "assign", "member": "worker", "text": "测试" }));
    let job = work(&s, "pc").remove(0);
    begin(&mut s, &job, ROUND_KEY).unwrap();
    member(&mut s, ROUND_KEY, "send_message", "第一条").unwrap();
    let first = command(&mut s, team, json!({ "op": "poll" }))["messages"][0]["id"].clone();
    member(&mut s, ROUND_KEY, "send_message", "第二条").unwrap();
    let later = s.write(NOW + 60_001, Origin::cli(), |w| w.team_command(OWNER, &json!({
        "op": "poll", "key": TEAM_KEY, "team": team
    }), "")).unwrap();
    assert_eq!(later["messages"].as_array().unwrap().len(), 1);
    assert_eq!(later["messages"][0]["text"], "第二条");
    let inbox = command(&mut s, team, json!({ "op": "inbox" }));
    assert_eq!(inbox["messages"][0]["id"], first);
    assert_eq!(inbox["messages"][0]["state"], "uncertain");
    assert_eq!(command(&mut s, team, json!({ "op": "ack", "ids": [first, later["messages"][0]["id"]] }))["updated"], 2);
}


#[test]
fn automatic_members_can_run_in_parallel_with_an_existing_card_reference() {
    let mut s = fixture();
    let team = create(&mut s, Some("default"));
    let a = command(&mut s, team, json!({ "op": "spawn", "member": "a", "profile": "工作" }));
    let b = command(&mut s, team, json!({ "op": "spawn", "member": "b", "profile": "工作" }));
    assert_ne!(a["host"], b["host"]);
    let card = s.write(NOW, Origin::ui(None), |w| {
        let board = w.resolve("default/main")?;
        Ok(w.exec(&board, &Actor::human(), Cmd::New {
            title: "卡片关联测试".into(), body: None, column: None, top: false, labels: vec![], from: None,
        })?.card)
    }).unwrap();
    let reference = format!("default/main#{}", card.id);
    let task = command(&mut s, team, json!({ "op": "assign", "member": "a", "text": "关联卡片", "card": reference }));
    command(&mut s, team, json!({ "op": "assign", "member": "b", "text": "独立检查" }));
    let pc = work(&s, "pc").remove(0);
    let desk = work(&s, "desk").remove(0);
    begin(&mut s, &pc, ROUND_KEY).unwrap();
    s.write(NOW, Origin::cli(), |w| w.team_begin("desk", "process2", OTHER_MACHINE, desk.id, NEXT_KEY)).unwrap();
    assert_eq!(results(&mut s, team, &task)["card"], reference);
    let after = s.read(|r| Ok(r.card(&r.resolve("default/main")?, card.id)?.card)).unwrap();
    assert_eq!(after.column, card.column);
    assert!(after.holder.is_none());
}

fn teams(s: &Store) -> Vec<TeamView> {
    s.read(|r| r.teams()).unwrap()
}

/// 执行一步，返回之后的团队视图；这一步要让 /api/stream 推一次（hosts 版本变了）
fn pushed<T>(s: &mut Store, what: &str, f: impl FnOnce(&mut Store) -> T) -> (T, Vec<TeamView>) {
    let (rev, hosts) = (s.rev().unwrap(), s.hosts_rev().unwrap());
    let out = f(s);
    assert!(s.rev().unwrap() > rev && s.hosts_rev().unwrap() > hosts, "{what}：没有推送");
    (out, teams(s))
}

#[test]
fn every_team_change_is_pushed_and_shown_in_the_read_only_view() {
    let mut s = fixture();
    assert!(teams(&s).is_empty());
    let (team, v) = pushed(&mut s, "建队", |s| create(s, Some("default")));
    assert_eq!((v[0].id, v[0].name.as_str(), v[0].harness.as_str(), v[0].host.as_str(), v[0].project.as_deref()), (team, "测试", "codex", "pc", Some("default")));
    let (_, v) = pushed(&mut s, "加成员", |s| spawn(s, team, "worker", "pc", false));
    let m = &v[0].members[0];
    assert_eq!((m.name.as_str(), m.host.as_str(), m.agent.as_str(), m.profile_name.as_str(), m.running), ("worker", "pc", "claude", "工作", false));
    assert!(m.task.is_none(), "还没派过活");

    let state = |v: &[TeamView]| {
        let m = &v[0].members[0];
        let t = m.task.as_ref().unwrap();
        (t.state.clone(), t.version, m.running)
    };
    let (_, v) = pushed(&mut s, "派活", |s| command(s, team, json!({ "op": "assign", "member": "worker", "text": "检查系统" })));
    assert_eq!(state(&v), ("queued".into(), 1, false));
    let first = work(&s, "pc").remove(0);
    let (_, v) = pushed(&mut s, "开始", |s| begin(s, &first, ROUND_KEY).unwrap());
    assert_eq!(state(&v), ("running".into(), 1, true));
    let (_, v) = pushed(&mut s, "报进度", |s| member(s, ROUND_KEY, "send_message", "看了一半").unwrap());
    assert_eq!((v[0].messages[0].kind.as_str(), v[0].messages[0].text.as_str(), v[0].messages[0].at), ("message", "看了一半", NOW));
    let (_, v) = pushed(&mut s, "提问", |s| member(s, ROUND_KEY, "ask_controller", "用哪个环境？").unwrap());
    assert_eq!(state(&v), ("waiting".into(), 1, true), "提问后这一轮还没退出，仍占着会话位");
    let (_, v) = pushed(&mut s, "补充要求", |s| command(s, team, json!({ "op": "send", "member": "worker", "text": "用默认环境" })));
    assert_eq!(state(&v), ("queued".into(), 2, true));
    let t = v[0].members[0].task.as_ref().unwrap();
    assert_eq!((t.text.as_str(), t.last.as_str()), ("检查系统", "用默认环境"));
    // 旧的一轮又发来消息：不投递给主控（superseded），视图里照样有，也要推送
    let (_, v) = pushed(&mut s, "过期版本的消息", |s| member(s, ROUND_KEY, "send_message", "旧进度").unwrap());
    let last = v[0].messages.last().unwrap();
    assert_eq!((last.text.as_str(), last.version, last.member, last.task), ("旧进度", 1, v[0].members[0].id, t.id));
    let done = TeamReport { idle: Some("end_turn".into()), ..Default::default() };
    let (_, v) = pushed(&mut s, "旧一轮结算", |s| report(s, &first, &done));
    assert_eq!(state(&v), ("queued".into(), 2, false));

    let next = work(&s, "pc").remove(0);
    begin(&mut s, &next, NEXT_KEY).unwrap();
    member(&mut s, NEXT_KEY, "report", "检查完了").unwrap();
    let (_, v) = pushed(&mut s, "结算", |s| report(s, &next, &done));
    assert_eq!(state(&v), ("review".into(), 2, false));
    assert_eq!(v[0].messages.last().unwrap().kind, "report");
    let task = v[0].members[0].task.as_ref().unwrap().id;
    let (_, v) = pushed(&mut s, "验收", |s| command(s, team, json!({ "op": "accept", "task": task })));
    assert_eq!(state(&v), ("done".into(), 2, false));

    command(&mut s, team, json!({ "op": "assign", "member": "worker", "text": "第二件" }));
    let (_, v) = pushed(&mut s, "停止", |s| command(s, team, json!({ "op": "stop", "member": "worker" })));
    assert_eq!(state(&v), ("canceled".into(), 1, false), "只看最近一个任务");
    spawn(&mut s, team, "second", "desk", false);
    let (_, v) = pushed(&mut s, "移除", |s| command(s, team, json!({ "op": "remove", "member": "worker" })));
    assert_eq!(v[0].members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["second"]);
    assert!(!v[0].messages.is_empty(), "移除的成员发过的消息还在");
    let (_, v) = pushed(&mut s, "关闭", |s| command(s, team, json!({ "op": "close" })));
    assert!(v.is_empty());
}

#[test]
fn team_view_is_clipped_and_leaves_out_private_fields() {
    let mut s = fixture();
    let team = create(&mut s, None);
    spawn(&mut s, team, "worker", "pc", false);
    let long = "字".repeat(300);
    command(&mut s, team, json!({ "op": "assign", "member": "worker", "text": long }));
    let job = work(&s, "pc").remove(0);
    begin(&mut s, &job, ROUND_KEY).unwrap();
    for i in 0..25 {
        member(&mut s, ROUND_KEY, "send_message", &format!("{i}{long}")).unwrap();
    }
    report(&mut s, &job, &TeamReport {
        idle: Some("end_turn".into()), acp: Some("acp-secret".into()), cwd: Some("/tmp/cwd-secret".into()),
        output: "output-secret".into(), lines: vec!["line-secret".into()], ..Default::default()
    });
    let v = teams(&s);
    let t = v[0].members[0].task.as_ref().unwrap();
    assert_eq!((t.text.as_str(), t.last.as_str()), ("字".repeat(200).as_str(), "字".repeat(200).as_str()));
    // 25 条进度加 1 条「停下来等主控」：只给最近 20 条，旧的在前
    let m = &v[0].messages;
    assert_eq!(m.len(), 20);
    assert!(m.windows(2).all(|w| w[0].id < w[1].id));
    assert!(m[0].text.starts_with("6字"), "{}", m[0].text);
    assert_eq!(m[0].text.chars().count(), 200);
    assert_eq!(m[19].kind, "waiting");
    let text = serde_json::to_string(&v).unwrap();
    for private in ["thread", "session", "secret", "acp", "cwd", "token", "key", "/tmp"] {
        assert!(!text.contains(private), "{private}：{text}");
    }
    // 另一个团队各看各的消息
    s.write(NOW, Origin::cli(), |w| w.team_command(OWNER, &json!({
        "op": "create", "name": "另一队", "harness": "claude", "session": "other", "host": "desk",
    }), NEXT_KEY)).unwrap();
    let v = teams(&s);
    assert_eq!(v.iter().map(|t| (t.name.as_str(), t.members.len(), t.messages.len())).collect::<Vec<_>>(), [("测试", 1, 20), ("另一队", 0, 0)]);
}

#[test]
fn member_model_comes_from_the_profile_then_from_its_machine() {
    let mut s = fixture();
    s.write(NOW, Origin::system(), |w| {
        w.profile_put(&Profile { name: "指定".into(), agent: "claude".into(), model: "opus".into(), ..Default::default() }, "test")?;
        Ok(())
    }).unwrap();
    let team = create(&mut s, None);
    spawn(&mut s, team, "local", "pc", false);
    command(&mut s, team, json!({ "op": "spawn", "member": "fixed", "profile": "指定", "host": "pc" }));
    let models = |s: &Store| teams(s)[0].members.iter().map(|m| (m.model.clone(), m.effort.clone())).collect::<Vec<_>>();
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(models(&s), [pair("", ""), pair("opus", "")], "机器没报过模型：空");
    s.write(NOW, Origin::cli(), |w| w.host_beat(&HostReport {
        name: "pc".into(), instance: "process".into(), teams: true,
        agents: vec![HostAgent { id: "claude".into(), name: "Claude Code".into(), found: true, model: "sonnet".into(), effort: "high".into(), ..Default::default() }],
        workspace: Some(HostWorkspace { path: "/tmp/work".into(), ..Default::default() }),
        ..Default::default()
    }, Some(MACHINE))).unwrap();
    assert_eq!(models(&s), [pair("sonnet", "high"), pair("opus", "")], "角色填了模型的不用机器上的");
}
