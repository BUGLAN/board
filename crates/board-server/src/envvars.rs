//! 共用环境变量的接口（board_core::envvars）：
//!
//! - `GET /api/env`：列表，密钥只给末尾 4 位（只给界面）
//! - `POST /api/env {key, project, value, secret}`：新增或修改一项（只能在登录后的界面上做）；`project` 空 = 全局；密钥留空保留原来的值
//! - `DELETE /api/env/{名字}?project=<项目>`：删掉一项（只能在界面上做；不带 project 删全局的）
//! - `GET /api/hosts/{名字}/env?project=<项目>`：这个项目派发时带上的（全局的，项目自己的覆盖同名的），完整的值；
//!   只给这台机器用的访问令牌（board host 上报时记下的那个），界面、其他机器的令牌都是 `NOT_LOGGED_IN`

use crate::auth::{human, Caller};
use crate::{client_of, parse, ApiError, ApiResult, AppState};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::{Extension, Json};
use board_core::envvars::{EnvValue, EnvVar};
use board_core::*;
use serde::Deserialize;
use serde_json::{json, Value};

pub(crate) async fn list(State(s): State<AppState>) -> ApiResult<Vec<EnvVar>> {
    let all = s.db(|st| st.read(|r| r.env_vars())).await?;
    Ok(Json(all.iter().map(EnvVar::masked).collect()))
}

pub(crate) async fn put(State(s): State<AppState>, Extension(caller): Extension<Caller>, h: HeaderMap, Json(v): Json<Value>) -> ApiResult<EnvVar> {
    let by = human(&caller).map_err(ApiError)?;
    let var: EnvVar = parse(v)?;
    let client = client_of(&h);
    let out = s.db(move |st| st.write(now_ms(), Origin::ui(client), |w| w.env_put(var, &by))).await?;
    s.poke();
    Ok(Json(out))
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ProjectQuery {
    #[serde(default)]
    project: String,
}

pub(crate) async fn remove(State(s): State<AppState>, Extension(caller): Extension<Caller>, h: HeaderMap, Path(key): Path<String>, Query(q): Query<ProjectQuery>) -> ApiResult<Value> {
    human(&caller).map_err(ApiError)?;
    let client = client_of(&h);
    s.db(move |st| st.write(now_ms(), Origin::ui(client), |w| w.env_rm(&key, q.project.trim()))).await?;
    s.poke();
    Ok(Json(json!({ "ok": true })))
}

/// board host 派发时取这个项目要带上的（含密钥原文）：只给这台机器用的访问令牌。没有「用服务器的」开关：
/// 值只设在派发的 agent 进程上，不写进机器上的任何配置
pub(crate) async fn for_host(State(s): State<AppState>, Extension(caller): Extension<Caller>, Path(name): Path<String>, Query(q): Query<ProjectQuery>) -> ApiResult<Vec<EnvValue>> {
    let Caller::Agent { token } = caller else {
        return Err(ApiError(BoardError::new(ErrorCode::NotLoggedIn, "环境变量的原文只发给 board host：界面上用 GET /api/env")));
    };
    let name = name.trim().to_string();
    let now = now_ms();
    let own = s.db(move |st| st.read(|r| r.host_uses_token(&name, token, now))).await?;
    if !own {
        return Err(ApiError(BoardError::new(
            ErrorCode::NotLoggedIn,
            "环境变量的原文只发给这台机器用的令牌：机器不在这台机器上，或它的令牌不是你用的这个；界面上用 GET /api/env（密钥打码）",
        )));
    }
    let project = q.project.trim().to_string();
    Ok(Json(s.db(move |st| st.read(|r| r.env_for(&project))).await?))
}
