//! 锁定「未整理」里的条目（PRD §8 规则 14；default/main#805）。
//!
//! 人锁住暂时做不完、又要一直看得到的条目：解锁之前它对所有人和 agent 只读，不能改、不能移走、不能收起，也不能经别的
//! 操作间接改到。和工作流状态的「锁定」（只能靠领取进入）、领取都无关。
//!
//! 检查都在这个文件里：卡片命令统一由 [`W::guard_lock`] 按 [`writes`] 列出的卡片查一遍（新增命令时编译器会要求在那里
//! 写明它改到哪些卡片）；不经过卡片命令的写（上传附件、派发拆解、删除标签 / 白板 / 项目……）各自调 [`W::ensure_unlocked`]、
//! [`W::ensure_none_locked`]。都在写事务里读最新的状态。
//!
//! 能锁的只有「未整理」列表里直接显示的条目，锁定时又不能移走、收起、拆解、删除，所以锁着的条目一定还在那里、没人持有。

use crate::engine::Cmd;
use crate::error::{BoardError, ErrorCode, Result};
use crate::model::*;
use crate::store::W;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::json;

/// 这条命令会改到的、已有的卡片（锁着就拒绝）
fn writes(cmd: &Cmd) -> Vec<i64> {
    match cmd {
        // 拆自一条：原条目记上「拆解过」、从列表里隐藏
        Cmd::New { from, .. } => from.iter().copied().collect(),
        Cmd::Merge { id, from, .. } => std::iter::once(*id).chain(from.iter().copied()).collect(),
        // 复制会在原卡上记一条动态，还可以顺带移走、删掉原卡
        Cmd::Copy { id, .. }
        | Cmd::Edit { id, .. }
        | Cmd::Move { id, .. }
        | Cmd::Comment { id, .. }
        | Cmd::Reply { id, .. }
        | Cmd::EditComment { id, .. }
        | Cmd::DeleteComment { id, .. }
        | Cmd::Submit { id, .. }
        | Cmd::GiveUp { id, .. }
        | Cmd::Label { id, .. }
        | Cmd::Delete { id }
        | Cmd::Later { id, .. }
        | Cmd::Unsplit { id } => vec![*id],
        // 看过是界面上的读；领取、心跳、释放只对工作流里的卡片有效；恢复、永久删除的是回收站里的卡片
        // （恢复拆出的卡会改到原条目，由 mark_split 检查）；锁定、解锁自己
        Cmd::Seen { .. } | Cmd::Claim { .. } | Cmd::Beat { .. } | Cmd::Release { .. } | Cmd::Restore { .. } | Cmd::Purge { .. } | Cmd::Lock { .. } => vec![],
    }
}

/// 这张卡片锁着没有（不存在的不算）
pub(crate) fn is_locked(conn: &Connection, board: i64, id: i64) -> Result<bool> {
    let at: Option<Option<i64>> =
        conn.query_row("SELECT locked_at FROM cards WHERE board = ?1 AND id = ?2", params![board, id], |r| r.get(0)).optional()?;
    Ok(at.flatten().is_some())
}

/// 锁着就拒绝（`CARD_LOCKED`）
pub(crate) fn ensure_unlocked(conn: &Connection, board: i64, id: i64) -> Result<()> {
    if is_locked(conn, board, id)? {
        return Err(BoardError::new(ErrorCode::CardLocked, format!("#{id} 已锁定，请先解锁（只有人能在界面上解锁）")).with_detail(json!({ "card": id })));
    }
    Ok(())
}

impl W<'_> {
    pub(crate) fn guard_lock(&self, board: i64, cmd: &Cmd) -> Result<()> {
        writes(cmd).into_iter().try_for_each(|id| self.ensure_unlocked(board, id))
    }

    pub(crate) fn ensure_unlocked(&self, board: i64, id: i64) -> Result<()> {
        ensure_unlocked(self.tx, board, id)
    }

    /// 一次动到很多卡片的删除（标签、白板、项目）：范围里有锁着的条目就拒绝，列出是哪几条。
    /// cond 接在 WHERE 后面（`c` 是 cards、`b` 是 boards），用参数 ?1
    pub(crate) fn ensure_none_locked(&self, cond: &str, p: impl rusqlite::ToSql, what: &str) -> Result<()> {
        let hit: Vec<String> = self.collect(
            &format!("SELECT b.project || '/' || b.key || '#' || c.id FROM cards c JOIN boards b ON b.id = c.board WHERE c.locked_at IS NOT NULL AND {cond} ORDER BY b.sort, c.id"),
            params![p],
            |r| r.get(0),
        )?;
        if hit.is_empty() {
            return Ok(());
        }
        Err(BoardError::new(ErrorCode::CardLocked, format!("{what}：{} 已锁定，请先解锁", hit.join("、"))).with_detail(json!({ "cards": hit })))
    }

    /// 锁定 / 解锁（[`Cmd::Lock`]）：位置、标签、描述、评论都不动；已经是这样的不变
    pub(crate) fn set_lock(&mut self, board: &BoardRef, actor: &Actor, id: i64, on: bool) -> Result<()> {
        if !actor.is_human() {
            return Err(BoardError::usage("锁定、解锁只能由人在界面上做"));
        }
        self.ensure_not_in_trash(board, id)?;
        let c = self.read().card(board, id)?.card;
        if c.column != INBOX {
            return Err(BoardError::usage(format!("#{id} 不在「{INBOX_NAME}」里：只能锁定「{INBOX_NAME}」里的条目")));
        }
        if c.locked_at.is_some() == on {
            return Ok(());
        }
        if on {
            if let Some(g) = c.inbox_group() {
                return Err(BoardError::usage(format!("#{id} 在「{}」里，不在「{INBOX_NAME}」的列表里，不能锁定", inbox_group_name(g))));
            }
            // 正在拆解的不能锁：锁上之后 agent 拆出的卡记不进来，派发的结果也写不到动态里
            let busy: bool =
                self.tx.query_row("SELECT COUNT(*) > 0 FROM dispatches WHERE board = ?1 AND card = ?2 AND state != 'done'", params![board.id, id], |r| r.get(0))?;
            if busy {
                return Err(BoardError::new(ErrorCode::AlreadyDispatched, format!("#{id} 有排队或正在跑的派发：先取消或停止它，再锁定")));
            }
        }
        self.tx.execute("UPDATE cards SET locked_at = ?1 WHERE board = ?2 AND id = ?3", params![on.then_some(self.now), board.id, id])?;
        self.track(board.id, id, actor, if on { "lock" } else { "unlock" }, if on { "锁定了条目" } else { "解锁了条目" })
    }
}
