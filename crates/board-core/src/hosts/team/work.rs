use super::*;

struct Round {
    id: i64,
    task: i64,
    version: i64,
    state: String,
    instance: Option<String>,
    text: String,
    cancel: i64,
    declaration: Option<String>,
    question: bool,
    runtime: Option<String>,
    reported: bool,
}

const ROUND_COLS: &str = "r.id, r.task, r.version, r.state, r.instance, r.text, r.cancel, r.declaration, r.question, r.runtime, r.reported";

fn round_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Round> {
    Ok(Round {
        id: r.get(0)?,
        task: r.get(1)?,
        version: r.get(2)?,
        state: r.get(3)?,
        instance: r.get(4)?,
        text: r.get(5)?,
        cancel: r.get(6)?,
        declaration: r.get(7)?,
        question: r.get(8)?,
        runtime: r.get(9)?,
        reported: r.get(10)?,
    })
}

fn clip(s: &str, bytes: usize) -> &str {
    &s[..s.floor_char_boundary(bytes.min(s.len()))]
}

fn clean_report(rep: &TeamReport) -> TeamReport {
    TeamReport {
        acp: rep.acp.as_deref().filter(|s| !s.is_empty() && s.len() <= 1024).map(str::to_string),
        cwd: rep.cwd.as_deref().filter(|s| !s.is_empty() && s.len() <= 8192).map(str::to_string),
        idle: rep.idle.as_deref().map(|s| clip(s, 128).to_string()),
        error: rep.error.as_deref().map(|s| clip(s, 8192).to_string()),
        output: clip(&rep.output, 256 * 1024).to_string(),
        lines: rep.lines.iter().skip(rep.lines.len().saturating_sub(LOG_KEEP)).map(|s| clip(s, 2048).to_string()).collect(),
    }
}

fn chat(h: &HostRow, member: &Member, round: &Round) -> ChatTask {
    let p = &member.profile;
    let env = h.agents.iter().find(|a| a.id == p.agent).and_then(|a| h.pick(a)).map(|e| e.env.clone());
    let model = if p.model.is_empty() { h.run_opts(&p.agent).0 } else { Some(p.model.clone()) };
    let text = if p.note.trim().is_empty() {
        round.text.clone()
    } else {
        format!("{}\n\n角色说明：\n{}", round.text, p.note)
    };
    ChatTask {
        id: member.id,
        agent: p.agent.clone(),
        env,
        model,
        effort: Some(p.effort.clone()).filter(|s| !s.is_empty()),
        profile: p.id.clone(),
        profile_name: p.name.clone(),
        provider: p.provider.clone(),
        acp: member.acp.clone(),
        prompts: vec![ChatPrompt { seq: round.id, text }],
        cancel: round.cancel,
        busy: true,
        cwd: member.cwd.clone(),
    }
}

impl R<'_> {
    pub(in crate::hosts) fn team_jobs(&self, h: &HostRow, now: i64) -> Result<Vec<TeamJob>> {
        if !h.teams {
            return Ok(vec![]);
        }
        let mut jobs = vec![];
        let mut st = self.conn.prepare(&format!(
            "SELECT {ROUND_COLS}, m.id, m.name, m.host_id, m.host, m.profile, m.cwd, m.acp, m.code, m.removed_at IS NULL, q.project
             FROM team_rounds r JOIN team_members m ON m.id = r.member JOIN teams q ON q.id = m.team
             WHERE m.host_id = ?1 AND (
               (r.state = 'running' AND r.instance = ?2) OR
               (?3 AND r.state = 'queued' AND m.removed_at IS NULL AND q.closed_at IS NULL AND NOT EXISTS (
                  SELECT 1 FROM team_rounds earlier WHERE earlier.member = m.id AND
                    (earlier.state = 'running' OR (earlier.state = 'queued' AND earlier.id < r.id))
               ))
             ) ORDER BY r.id",
        ))?;
        let mut rows = st.query(params![h.id, h.instance, W::can_start(h, now)])?;
        while let Some(row) = rows.next()? {
            let round = round_row(row)?;
            let running = round.state == "running";
            let profile: String = row.get(15)?;
            let profile: Profile = serde_json::from_str(&profile)
                .map_err(|e| BoardError::new(ErrorCode::Internal, format!("读取团队角色失败：{e}")))?;
            if !running && profiles::fit(&profile, h, now).is_err() {
                continue;
            }
            let member = Member {
                id: row.get(11)?,
                name: row.get(12)?,
                host_id: row.get(13)?,
                host: row.get(14)?,
                profile,
                cwd: row.get(16)?,
                acp: row.get(17)?,
                code: row.get(18)?,
                active: row.get(19)?,
            };
            let mut chat = match &round.runtime {
                Some(raw) => serde_json::from_str::<ChatTask>(raw)
                    .map_err(|e| BoardError::new(ErrorCode::Internal, format!("读取团队执行环境失败：{e}")))?,
                None => chat(h, &member, &round),
            };
            chat.cancel = round.cancel;
            jobs.push(TeamJob { id: round.id, member: member.id, task: round.task, version: round.version, code: member.code, project: row.get(20)?, chat, running });
        }
        Ok(jobs)
    }
}

impl W<'_> {
    fn team_host(&self, host: &str, instance: &str, token: i64) -> Result<HostRow> {
        self.read().host_owned_by_proc(host, instance, Some(token))?;
        self.host_of(host, instance)
    }

    fn team_host_round(&self, id: i64, host: i64) -> Result<(Round, i64)> {
        self.tx.query_row(
            &format!("SELECT {ROUND_COLS}, m.id FROM team_rounds r JOIN team_members m ON m.id = r.member WHERE r.id = ?1 AND m.host_id = ?2"),
            params![id, host], |row| Ok((round_row(row)?, row.get(11)?)),
        ).optional()?.ok_or_else(|| missing("团队执行轮次"))
    }

    /// 从机器收到显式开始请求后事务占位。重复开始不会重新授权，也不会再启动该轮。
    pub fn team_begin(&mut self, host: &str, instance: &str, token: i64, id: i64, key: &str) -> Result<()> {
        let h = self.team_host(host, instance, token)?;
        let (round, member) = self.team_host_round(id, h.id)?;
        if round.state != "queued" {
            return Err(BoardError::usage("团队执行轮次已领取或已结束"));
        }
        if !h.teams || !Self::can_start(&h, self.now) {
            return Err(BoardError::usage(format!("机器「{}」不能开始新的团队任务", h.name)));
        }
        let available: bool = self.tx.query_row(
            "SELECT NOT EXISTS (
                SELECT 1 FROM team_rounds WHERE member = ?1 AND (state = 'running' OR (state = 'queued' AND id < ?2))
             )",
            params![member, id], |r| r.get(0),
        )?;
        if !available {
            return Err(BoardError::usage("该成员还有之前的执行轮次"));
        }
        if self.sessions_on(&h)? >= h.max {
            return Err(BoardError::usage(format!("机器「{}」没有空位（最多 {} 个会话同时跑）", h.name, h.max)));
        }
        let member = self.tx.query_row(
            &format!("SELECT {MEMBER_COLS} FROM team_members m JOIN teams q ON q.id = m.team
                      LEFT JOIN hosts h ON h.id = m.host_id WHERE m.id = ?1 AND m.removed_at IS NULL AND q.closed_at IS NULL"),
            [member], member_row,
        ).optional()?.ok_or_else(|| missing("团队成员"))?;
        profiles::fit(&member.profile, &h, self.now).map_err(|e| BoardError::new(ErrorCode::AgentNotOnHost, e))?;
        if !valid_key_input(key) {
            return Err(BoardError::new(ErrorCode::Internal, "无法生成执行轮次密钥"));
        }
        self.tx.execute(
            "UPDATE team_rounds SET state = 'running', instance = ?2, runtime = ?3, key_hash = ?4 WHERE id = ?1",
            params![id, instance, encode(&chat(&h, &member, &round))?, &key_hash(key)[..]],
        )?;
        self.tx.execute(
            "UPDATE team_tasks SET state = 'running' WHERE id = ?1 AND version = ?2 AND state = 'queued'",
            params![round.task, round.version],
        )?;
        self.touch_hosts();
        Ok(())
    }

    /// 任务最终状态只由匹配的执行轮次结算。重复或迟到的报告不能产生第二次完成通知。
    pub fn team_report(&mut self, host: &str, instance: &str, token: i64, id: i64, rep: &TeamReport) -> Result<()> {
        let h = self.team_host(host, instance, token)?;
        let (round, member) = self.team_host_round(id, h.id)?;
        if round.state != "running" {
            if round.instance.is_some() && !round.reported {
                let late = clean_report(rep);
                self.tx.execute("UPDATE team_rounds SET late = ?2, reported = 1 WHERE id = ?1", params![id, encode(&late)?])?;
            }
            return Ok(());
        }
        if round.instance.as_deref() != Some(instance) {
            return Err(missing("团队执行轮次"));
        }
        if rep.error.is_none() && rep.idle.is_none() {
            return Err(BoardError::usage("缺少执行轮次的结束原因"));
        }
        let late_host = !h.online(self.now);
        if late_host {
            self.team_host_lost(h.id, false, "机器掉线")?;
            let late = clean_report(rep);
            self.tx.execute("UPDATE team_rounds SET late = ?2, reported = 1 WHERE id = ?1", params![id, encode(&late)?])?;
            return Ok(());
        }
        let rep = clean_report(rep);
        let reason = rep.error.as_deref().or(rep.idle.as_deref()).unwrap_or_default();
        let (state, notify) = match (round.cancel != 0, rep.idle.as_deref(), rep.error.as_deref()) {
            (true, _, _) | (_, Some("cancelled" | "canceled"), None) => ("canceled", Some("canceled")),
            (_, _, Some(_)) => ("failed", Some("failed")),
            (_, Some("end_turn"), None) if round.question => ("waiting", None),
            (_, Some("end_turn"), None) if round.declaration.is_some() => ("review", Some("report")),
            (_, Some("end_turn"), None) => ("waiting", Some("waiting")),
            _ => ("failed", Some("failed")),
        };
        self.tx.execute(
            "UPDATE team_rounds SET reported = 1, acp = ?2, cwd = ?3, output = ?4, lines = ?5 WHERE id = ?1",
            params![id, rep.acp, rep.cwd, rep.output, encode(&rep.lines)?],
        )?;
        self.tx.execute(
            "UPDATE team_members SET acp = COALESCE(?2, acp), cwd = COALESCE(?3, cwd) WHERE id = ?1",
            params![member, rep.acp, rep.cwd],
        )?;
        let note = match state {
            "review" => round.declaration.as_deref().unwrap_or_default(),
            "waiting" => "本轮结束，成员没有提交完成报告，可发消息继续",
            "canceled" => "成员执行已停止",
            _ => reason,
        };
        self.team_finish(&round, state, reason, notify.map(|kind| (kind, note)), round.declaration.as_deref())?;
        Ok(())
    }

    fn team_finish(&mut self, round: &Round, state: &str, reason: &str, notification: Option<(&str, &str)>, declaration: Option<&str>) -> Result<()> {
        self.tx.execute(
            "UPDATE team_rounds SET state = ?2, reason = ?3, key_hash = NULL WHERE id = ?1",
            params![round.id, state, reason],
        )?;
        let changed = self.tx.execute(
            "UPDATE team_tasks SET state = ?3, result = ?4 WHERE id = ?1 AND version = ?2 AND state IN ('queued', 'running', 'waiting')",
            params![round.task, round.version, state, declaration.filter(|_| state == "review")],
        )?;
        if let Some((kind, text)) = notification {
            self.team_notify(round.id, kind, text, changed > 0)?;
        }
        self.touch_hosts();
        Ok(())
    }

    /// 机器退出、掉线、换进程时释放已领取的会话位。移除机器还需要结算它的待执行轮次。
    pub(in crate::hosts) fn team_host_lost(&mut self, host: i64, removed: bool, reason: &str) -> Result<()> {
        let rounds = self.collect(
            &format!("SELECT {ROUND_COLS} FROM team_rounds r JOIN team_members m ON m.id = r.member WHERE m.host_id = ?1
                      AND (r.state = 'running' OR (?2 AND r.state = 'queued')) ORDER BY r.id"),
            params![host, removed], round_row,
        )?;
        for round in rounds {
            let state = if round.cancel != 0 { "canceled" } else { "failed" };
            self.team_finish(&round, state, reason, Some((state, reason)), None)?;
        }
        Ok(())
    }
}
