//! 协作只有三种调用身份。主控需要普通访问令牌和团队密钥；机器使用自己的
//! host 令牌与实例名；成员只有本轮的回报权，没有可选的团队、成员或接收者。
//! 登录后的界面只能看：`GET /api/teams` 返回活跃团队的只读视图，不含主控会话、密钥和完整输出。
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::{Extension, Json};
use board_core::hosts::TeamReport;
use board_core::{now_ms, BoardError, ErrorCode, Origin, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{bearer, human, random_hex, Caller};
use crate::{parse, ApiResult, AppState};

fn token(caller: Caller) -> Result<i64> {
    match caller {
        Caller::Agent { token } => Ok(token),
        Caller::Human { .. } => Err(BoardError::code(ErrorCode::NotLoggedIn)),
    }
}

pub(crate) async fn command(State(s): State<AppState>, Extension(caller): Extension<Caller>, Json(req): Json<Value>) -> ApiResult<Value> {
    let owner = token(caller)?;
    let key = if req["op"] == "create" { random_hex(32) } else { String::new() };
    let out = s.db(move |st| st.write(now_ms(), Origin::cli(), |w| w.team_command(owner, &req, &key))).await?;
    s.poke();
    Ok(Json(out))
}

pub(crate) async fn list(State(s): State<AppState>, Extension(caller): Extension<Caller>) -> ApiResult<Value> {
    human(&caller)?;
    let teams = s.db(|st| st.read(|r| r.teams())).await?;
    Ok(Json(json!({ "teams": teams })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    op: String,
    text: String,
}

pub(crate) async fn member(State(s): State<AppState>, headers: HeaderMap, Json(req): Json<Value>) -> ApiResult<Value> {
    let key = bearer(&headers).filter(|k| k.len() == 64 && k.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| BoardError::code(ErrorCode::InvalidToken))?.to_string();
    let Member { op, text } = parse(req)?;
    if !matches!(op.as_str(), "report" | "ask_controller" | "send_message") {
        return Err(BoardError::code(ErrorCode::NotAuthor).into());
    }
    let out = s.db(move |st| st.write(now_ms(), Origin::cli(), |w| w.team_member(&key, &op, &text))).await?;
    s.poke();
    Ok(Json(out))
}

#[derive(Deserialize)]
struct Begin {
    instance: String,
}

pub(crate) async fn begin(
    State(s): State<AppState>, Extension(caller): Extension<Caller>, Path((host, id)): Path<(String, i64)>, Json(req): Json<Value>,
) -> ApiResult<Value> {
    let owner = token(caller)?;
    let Begin { instance } = parse(req)?;
    let key = random_hex(32);
    let out = s.db(move |st| st.write(now_ms(), Origin::cli(), |w| {
        w.team_begin(&host, &instance, owner, id, &key)?;
        Ok(json!({ "key": key }))
    })).await?;
    s.poke();
    Ok(Json(out))
}

pub(crate) async fn report(
    State(s): State<AppState>, Extension(caller): Extension<Caller>, Path((host, id)): Path<(String, i64)>, Json(mut req): Json<Value>,
) -> ApiResult<Value> {
    let owner = token(caller)?;
    let instance: String = parse(req["instance"].take())?;
    let report: TeamReport = parse(req)?;
    s.db(move |st| st.write(now_ms(), Origin::cli(), |w| {
        w.team_report(&host, &instance, owner, id, &report)
    })).await?;
    s.poke();
    Ok(Json(json!({"ok": true})))
}
