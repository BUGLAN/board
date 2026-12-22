use super::*;

const DELIVERY_GAP_MS: i64 = 60_000;
const POLL_LIMIT: usize = 100;
const ACK_LIMIT: usize = 500;

impl W<'_> {
    pub(super) fn team_inbox(&mut self, team: &Team, poll: bool) -> Result<Value> {
        if poll && !team.active {
            return Ok(json!({ "active": false, "messages": [] }));
        }
        // 监听程序可能在向 Harness 提交的途中退出。保留这批 ID 供主控查证，不再自动提交。
        self.tx.execute(
            "UPDATE team_messages SET state = 'uncertain' WHERE team = ?1 AND state = 'delivering' AND delivery_at <= ?2",
            params![team.id, self.now - DELIVERY_GAP_MS],
        )?;
        let rows: Vec<(i64, Value)> = self.collect(
            "SELECT n.id, m.name, r.task, r.version, n.kind, n.text, n.state, n.at FROM team_messages n
             JOIN team_rounds r ON r.id = n.round JOIN team_members m ON m.id = r.member
             WHERE n.team = ?1 AND ((?2 AND n.state = 'pending') OR (NOT ?2 AND n.state IN ('pending', 'delivering', 'submitted', 'uncertain')))
             ORDER BY n.id LIMIT ?3",
            params![team.id, poll, if poll { POLL_LIMIT as i64 } else { -1 }],
            |r| {
                let id: i64 = r.get(0)?;
                Ok((id, json!({
                    "id": id, "member": r.get::<_, String>(1)?, "task": r.get::<_, i64>(2)?, "version": r.get::<_, i64>(3)?,
                    "kind": r.get::<_, String>(4)?, "text": r.get::<_, String>(5)?,
                    "state": if poll { "delivering".into() } else { r.get::<_, String>(6)? }, "at": r.get::<_, i64>(7)?,
                })))
            },
        )?;
        if poll && !rows.is_empty() {
            let mut update = self.tx.prepare_cached(
                "UPDATE team_messages SET state = 'delivering', delivery_at = ?2 WHERE id = ?1",
            )?;
            for (id, _) in &rows {
                update.execute(params![id, self.now])?;
            }
            // 分批取时仍有待发消息，通知监听程序再取一次。有消息的新写入也会推进同一版本。
            if rows.len() == POLL_LIMIT {
                self.touch_hosts();
            }
        }
        let messages: Vec<Value> = rows.into_iter().map(|(_, v)| v).collect();
        Ok(json!({ "active": team.active, "messages": messages }))
    }

    pub(super) fn team_ack(&mut self, team: i64, req: &TeamRequest) -> Result<Value> {
        let ids = req.ids.as_deref().ok_or_else(|| BoardError::usage("缺少消息编号"))?;
        if ids.len() > ACK_LIMIT {
            return Err(BoardError::usage(format!("一次最多处理 {ACK_LIMIT} 条消息")));
        }
        let delivered = req.op == "delivered";
        let state = if delivered {
            match req.state.as_deref() {
                Some("submitted") => "submitted",
                Some("uncertain") => "uncertain",
                _ => return Err(BoardError::usage("投递结果应为 submitted 或 uncertain")),
            }
        } else {
            "acked"
        };
        let mut st = self.tx.prepare_cached(
            "UPDATE team_messages SET state = ?3 WHERE team = ?1 AND id = ?2 AND
             ((?4 AND state = 'delivering') OR (NOT ?4 AND state IN ('pending', 'delivering', 'submitted', 'uncertain')))",
        )?;
        let mut updated = 0;
        for id in ids {
            updated += st.execute(params![team, id, state, delivered])?;
        }
        Ok(json!({ "updated": updated }))
    }

    pub(super) fn team_notify(&mut self, round: i64, kind: &str, text: &str, current: bool) -> Result<i64> {
        let state = if current { "pending" } else { "superseded" };
        self.tx.execute(
            "INSERT INTO team_messages (team, round, kind, text, state, at)
             SELECT m.team, r.id, ?2, ?3, ?4, ?5 FROM team_rounds r JOIN team_members m ON m.id = r.member WHERE r.id = ?1",
            params![round, kind, text, state, self.now],
        )?;
        let id = self.tx.last_insert_rowid();
        // 过期版本的消息不投递给主控，但界面的团队视图照样列出，也要推送
        self.touch_hosts();
        Ok(id)
    }

    /// 动态 MCP 令牌只代表当前正在执行的这一轮。请求没有接收人，所有消息都归成员自己的主控。
    pub fn team_member(&mut self, key: &str, op: &str, text: &str) -> Result<Value> {
        let unauthorized = || BoardError::new(ErrorCode::NotLoggedIn, "团队成员的本轮授权无效");
        if !valid_key_input(key) {
            return Err(unauthorized());
        }
        let row: Option<(i64, bool)> = self.tx.query_row(
            "SELECT r.id, r.version = t.version FROM team_rounds r JOIN team_tasks t ON t.id = r.task
             JOIN team_members m ON m.id = r.member JOIN teams q ON q.id = m.team JOIN hosts h ON h.id = m.host_id
             WHERE r.key_hash = ?1 AND r.state = 'running' AND r.cancel = 0 AND h.instance = r.instance
             AND q.closed_at IS NULL AND m.removed_at IS NULL AND h.off_at IS NULL AND h.beat_at + ?2 > ?3",
            params![&key_hash(key)[..], HOST_GAP_MS, self.now],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional()?;
        let (round, current) = row.ok_or_else(unauthorized)?;
        let text = text_input(text)?;
        match op {
            "report" => {
                // 先留下完成声明。等 host 收齐最后一段输出后才通知主控并进入待验收。
                self.tx.execute("UPDATE team_rounds SET declaration = ?2, question = 0 WHERE id = ?1", params![round, text])?;
                Ok(json!({ "ok": true }))
            }
            "ask_controller" => {
                self.tx.execute("UPDATE team_rounds SET question = 1 WHERE id = ?1", [round])?;
                if current {
                    self.tx.execute(
                        "UPDATE team_tasks SET state = 'waiting' WHERE id = (SELECT task FROM team_rounds WHERE id = ?1)",
                        [round],
                    )?;
                }
                let id = self.team_notify(round, "question", text, current)?;
                Ok(json!({ "id": id }))
            }
            "send_message" => {
                let id = self.team_notify(round, "message", text, current)?;
                Ok(json!({ "id": id }))
            }
            _ => Err(BoardError::usage("成员只能报告结果、向主控提问或发送消息")),
        }
    }
}
