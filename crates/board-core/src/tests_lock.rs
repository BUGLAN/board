//! 锁定「未整理」里的条目（PRD §8 规则 14；default/main#805）：锁着时对所有人和 agent 只读，直接的命令、批量、关联操作都拦。

use crate::releases::{ReleaseCommit, ReleaseSync};
use crate::*;

const T0: i64 = 1_700_000_000_000;
const B: &str = "default/main";

fn open(dir: &tempfile::TempDir) -> Store {
    let mut s = Store::open(&dir.path().join("b.db")).unwrap();
    s.ensure_default(T0).unwrap();
    s
}

fn human() -> Actor {
    Actor::human()
}
fn alpha() -> Actor {
    Actor::agent("alpha")
}

fn ui<T>(s: &mut Store, f: impl FnOnce(&mut W, &BoardRef) -> Result<T>) -> Result<T> {
    s.write(T0, Origin::ui(None), |w| {
        let b = w.resolve(B)?;
        f(w, &b)
    })
}

fn exec(s: &mut Store, who: &Actor, cmd: Cmd) -> Result<CardDetail> {
    ui(s, |w, b| w.exec(b, who, cmd))
}

fn entry(title: &str, from: Option<i64>) -> Cmd {
    Cmd::New { title: title.into(), body: Some("描述".into()), column: Some(INBOX.into()), top: false, labels: vec![], from }
}
fn add(s: &mut Store, title: &str) -> i64 {
    exec(s, &alpha(), entry(title, None)).unwrap().card.id
}
fn lock(id: i64, on: bool) -> Cmd {
    Cmd::Lock { id, on }
}
fn mv(id: i64, col: &str) -> Cmd {
    Cmd::Move { id, column: col.into(), top: false, index: None, order: None, before: None, after: None }
}

fn detail(s: &Store, id: i64) -> CardDetail {
    s.read(|r| r.card(&r.resolve(B)?, id)).unwrap()
}
/// 卡片的全部内容（字段、动态、附件）：前后比一下就知道有没有被改到
fn whole(s: &Store, id: i64) -> serde_json::Value {
    serde_json::to_value(detail(s, id)).unwrap()
}
fn inbox(s: &Store) -> Vec<i64> {
    s.read(|r| r.board_snapshot(&r.resolve(B)?, T0, true)).unwrap().cols[INBOX].clone()
}

#[track_caller]
fn denied<T: std::fmt::Debug>(r: Result<T>, id: i64) {
    let e = r.expect_err("锁着应当被拒绝");
    assert_eq!(e.code, ErrorCode::CardLocked, "{e}");
    assert!(e.message.contains(&format!("#{id}")) && e.message.contains("请先解锁"), "{e}");
}

/// 只有人能锁、能解；位置、顺序、计数都不动；重复执行不变；重新打开数据库还锁着；解锁只解锁
#[test]
fn only_humans_lock_and_nothing_else_moves() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(&dir);
    let ids = [add(&mut s, "一"), add(&mut s, "二"), add(&mut s, "三")];
    let todo = exec(&mut s, &human(), Cmd::New { title: "工作流里的".into(), body: None, column: None, top: false, labels: vec![], from: None }).unwrap().card.id;
    let count = |s: &Store| s.read(|r| r.workspace(T0)).unwrap().projects[0].boards[0].counts[INBOX];

    assert_eq!(exec(&mut s, &alpha(), lock(ids[1], true)).unwrap_err().code, ErrorCode::Usage, "agent 不能锁");
    assert_eq!(exec(&mut s, &human(), lock(todo, true)).unwrap_err().code, ErrorCode::Usage, "只能锁「未整理」里的");
    assert_eq!(exec(&mut s, &human(), lock(99, true)).unwrap_err().code, ErrorCode::NotFound);

    let d = exec(&mut s, &human(), lock(ids[1], true)).unwrap();
    assert_eq!(d.card.locked_at, Some(T0));
    assert_eq!((d.card.column.as_str(), d.card.later_at), (INBOX, None));
    assert_eq!((inbox(&s), count(&s)), (ids.to_vec(), 3), "不置顶、不收起，照样计数");
    let before = whole(&s, ids[1]);
    exec(&mut s, &human(), lock(ids[1], true)).unwrap();
    assert_eq!(whole(&s, ids[1]), before, "再锁一次不变，也不再记动态");
    assert_eq!(exec(&mut s, &alpha(), lock(ids[1], false)).unwrap_err().code, ErrorCode::Usage, "agent 不能解锁");

    drop(s);
    let mut s = open(&dir);
    assert_eq!(whole(&s, ids[1]), before, "重启后还锁着");
    // 看过是读，照常
    exec(&mut s, &human(), Cmd::Seen { id: Some(ids[1]) }).unwrap();
    let d = exec(&mut s, &human(), lock(ids[1], false)).unwrap();
    assert_eq!((d.card.locked_at, d.card.column.as_str(), d.card.holder), (None, INBOX, None), "解锁不移动、不领取");
    assert_eq!(inbox(&s), ids.to_vec());
    // agent 可以在「未整理」和待办之间移动（规则 11）：解锁之后才行，再锁上又移不走
    for col in ["todo", INBOX] {
        assert_eq!(exec(&mut s, &alpha(), mv(ids[1], col)).unwrap().card.column, col);
    }
    exec(&mut s, &human(), lock(ids[1], true)).unwrap();
    denied(exec(&mut s, &alpha(), mv(ids[1], "todo")), ids[1]);
}

/// 每一条会改到卡片的命令：人（包括锁它的人）和 agent 都被拒绝，内容一点没变
#[test]
fn locked_entry_is_read_only_for_everyone() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(&dir);
    let (id, other) = (add(&mut s, "长期问题"), add(&mut s, "别的"));
    let l = s.write(T0, Origin::ui(None), |w| w.create_label("default", "bug", None, false)).unwrap().id;
    let c = exec(&mut s, &human(), Cmd::Comment { id, text: "先留着".into() }).unwrap().activity.last().unwrap().id;
    exec(&mut s, &human(), lock(id, true)).unwrap();
    let before = whole(&s, id);

    let cmds = || {
        vec![
            Cmd::Edit { id, title: Some("改".into()), body: None },
            Cmd::Edit { id, title: None, body: Some("改".into()) },
            mv(id, "todo"),
            Cmd::Move { id, column: INBOX.into(), top: true, index: None, order: None, before: None, after: None },
            Cmd::Comment { id, text: "评论".into() },
            Cmd::Reply { id, text: "评论".into(), column: "todo".into() },
            Cmd::EditComment { id, activity: c, text: "改".into() },
            Cmd::DeleteComment { id, activity: c },
            Cmd::Label { id, add: vec![l], remove: vec![] },
            Cmd::Later { id, on: true },
            Cmd::Delete { id },
            Cmd::Merge { id, from: vec![other], title: None, body: None },
            Cmd::Merge { id: other, from: vec![id], title: None, body: None },
            entry("拆出来", Some(id)),
            Cmd::Unsplit { id },
            Cmd::Copy { id, title: "复制".into(), body: None, column: None, labels: vec![], files: false, move_to: None, trash: false },
        ]
    };
    for who in [human(), alpha()] {
        for cmd in cmds() {
            denied(exec(&mut s, &who, cmd), id);
        }
        assert!(exec(&mut s, &who, Cmd::Claim { id: Some(id) }).is_err(), "「未整理」不能领取");
    }
    denied(ui(&mut s, |w, b| w.dispatch_create(b, id, "mbp", None, None, &human())), id);
    denied(s.attach(T0, &BoardRef { id: 1, project: "default".into(), key: "main".into() }, Some(id), &alpha(), "a.txt", b"x"), id);
    assert_eq!(whole(&s, id), before);
    assert_eq!(inbox(&s), vec![id, other], "没有多出卡片，也没有少");

    exec(&mut s, &human(), lock(id, false)).unwrap();
    for cmd in cmds().into_iter().take(5) {
        exec(&mut s, &human(), cmd).unwrap();
    }
}

/// 批量：锁着的进 failed、一点没变，其他照常
#[test]
fn batches_skip_locked_entries() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(&dir);
    let ids: Vec<i64> = ["一", "二", "三"].iter().map(|t| add(&mut s, t)).collect();
    let l = s.write(T0, Origin::ui(None), |w| w.create_label("default", "bug", None, false)).unwrap().id;
    exec(&mut s, &human(), lock(ids[1], true)).unwrap();
    let before = whole(&s, ids[1]);

    let r = ui(&mut s, |w, b| w.label_batch(b, &human(), &ids, &[l], &[])).unwrap();
    assert_eq!(r.changed, vec![ids[0], ids[2]]);
    assert_eq!(r.failed.iter().map(|f| (f.id, f.code)).collect::<Vec<_>>(), vec![(ids[1], ErrorCode::CardLocked)]);
    for op in [CardBatchOp::Later { on: true }, CardBatchOp::Later { on: false }, CardBatchOp::Delete, CardBatchOp::Restore, CardBatchOp::Move { column: "todo".into() }] {
        let r = ui(&mut s, |w, b| w.card_batch(b, &human(), &op, &ids)).unwrap();
        assert_eq!(r.ok, vec![ids[0], ids[2]], "{op:?}");
        assert_eq!(r.failed.iter().map(|f| f.id).collect::<Vec<_>>(), vec![ids[1]], "{op:?}");
    }
    assert_eq!(whole(&s, ids[1]), before);
    assert_eq!(inbox(&s), vec![ids[1]]);
}

/// 间接的：恢复拆出的卡会把原条目重新藏起来、撤销拆解会删掉拆出的卡、删标签 / 白板 / 项目会连带改掉锁着的条目
#[test]
fn related_operations_do_not_reach_locked_entries() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(&dir);
    let p = add(&mut s, "原条目");
    let kid = exec(&mut s, &human(), entry("拆出的", Some(p))).unwrap().card.id;
    assert_eq!(exec(&mut s, &human(), lock(p, true)).unwrap_err().code, ErrorCode::Usage, "拆解过的不在列表里，不能锁");
    exec(&mut s, &human(), lock(kid, true)).unwrap();
    denied(exec(&mut s, &human(), Cmd::Unsplit { id: p }), kid);
    assert_eq!(inbox(&s), vec![p, kid], "撤销拆解整个不做");
    exec(&mut s, &human(), lock(kid, false)).unwrap();
    exec(&mut s, &human(), Cmd::Unsplit { id: p }).unwrap();

    let l = s.write(T0, Origin::ui(None), |w| w.create_label("default", "bug", None, false)).unwrap().id;
    exec(&mut s, &human(), Cmd::Label { id: p, add: vec![l], remove: vec![] }).unwrap();
    s.write(T0, Origin::ui(None), |w| w.create_project("别的", "other", "", None, NewBoard { name: "白板".into(), key: "main".into(), desc: String::new() })).unwrap();
    exec(&mut s, &human(), lock(p, true)).unwrap();
    let before = whole(&s, p);
    denied(exec(&mut s, &human(), Cmd::Restore { id: kid }), p);
    denied(s.write(T0, Origin::ui(None), |w| w.delete_label("default", l)), p);
    denied(s.write(T0, Origin::ui(None), |w| w.delete_board(B)), p);
    denied(s.write(T0, Origin::ui(None), |w| w.delete_project("default")), p);
    s.write(T0, Origin::ui(None), |w| w.delete_project("other")).unwrap();
    // 发版同步给卡片打版本标签：锁着的列出来，不影响别的卡
    let done = exec(&mut s, &human(), Cmd::New { title: "做完的".into(), body: None, column: None, top: false, labels: vec![], from: None }).unwrap().card.id;
    let commits = vec![ReleaseCommit { h: "abc1234".into(), at: T0, s: "feat: x".into(), cards: vec![format!("main#{p}"), format!("main#{done}")] }];
    let r = s.write(T0, Origin::cli(), |w| w.sync_release(ReleaseSync { project: "default".into(), name: "v1.0.0".into(), released_at: T0, commits })).unwrap();
    assert_eq!((r.added, r.locked), (vec![format!("main#{done}")], vec![format!("main#{p}")]));
    assert_eq!(whole(&s, p), before);

    exec(&mut s, &human(), lock(p, false)).unwrap();
    exec(&mut s, &human(), Cmd::Restore { id: kid }).unwrap();
    s.write(T0, Origin::ui(None), |w| w.delete_label("default", l)).unwrap();
}

/// 锁定要列表里看得到：收起的先放回；正在拆解的先取消
#[test]
fn hidden_or_dispatched_entries_cannot_be_locked() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(&dir);
    let id = add(&mut s, "收起的");
    exec(&mut s, &human(), Cmd::Later { id, on: true }).unwrap();
    assert_eq!(exec(&mut s, &human(), lock(id, true)).unwrap_err().code, ErrorCode::Usage);
    exec(&mut s, &human(), Cmd::Later { id, on: false }).unwrap();

    let rep = HostReport {
        name: "mbp".into(),
        instance: "i1".into(),
        agents: vec![HostAgent { id: "claude".into(), name: "Claude Code".into(), version: "2.4.1".into(), found: true, ..Default::default() }],
        workspace: Some(HostWorkspace { path: "/tmp".into(), ..Default::default() }),
        ..Default::default()
    };
    s.write(T0, Origin::cli(), |w| w.host_beat(&rep, Some(1))).unwrap();
    let d = ui(&mut s, |w, b| w.dispatch_create(b, id, "mbp", None, None, &human())).unwrap();
    assert_eq!(exec(&mut s, &human(), lock(id, true)).unwrap_err().code, ErrorCode::AlreadyDispatched);
    s.write(T0, Origin::ui(None), |w| w.dispatch_cancel(d.id, &human(), "人")).unwrap();
    exec(&mut s, &human(), lock(id, true)).unwrap();
}

/// 别的连接一直在改时锁上：锁定提交之后没有一次修改能进来
#[test]
fn lock_wins_over_concurrent_writes() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(&dir);
    let id = add(&mut s, "并发");
    let path = dir.path().join("b.db");
    let (tx, started) = std::sync::mpsc::channel();
    let t = std::thread::spawn(move || {
        let mut other = Store::open(&path).unwrap();
        for n in 0.. {
            // 让出写锁：一直占着会把锁定那一次饿住
            std::thread::sleep(std::time::Duration::from_millis(2));
            match exec(&mut other, &alpha(), Cmd::Edit { id, title: Some(format!("第 {n} 次")), body: None }) {
                Ok(_) => tx.send(()).unwrap_or(()),
                Err(e) => return e.code,
            }
        }
        unreachable!()
    });
    started.recv().unwrap();
    exec(&mut s, &human(), lock(id, true)).unwrap();
    let before = whole(&s, id);
    assert_eq!(t.join().unwrap(), ErrorCode::CardLocked);
    assert_eq!(whole(&s, id), before);
}

/// 旧数据库的卡片没有 locked_at 列：迁移后都没锁
#[test]
fn old_cards_are_not_locked() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = open(&dir);
    let id = add(&mut s, "旧条目");
    drop(s);
    rusqlite::Connection::open(dir.path().join("b.db")).unwrap().execute_batch("ALTER TABLE cards DROP COLUMN locked_at").unwrap();
    let mut s = open(&dir);
    assert_eq!(detail(&s, id).card.locked_at, None);
    exec(&mut s, &human(), lock(id, true)).unwrap();
}
