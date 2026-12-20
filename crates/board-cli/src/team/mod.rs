//! 主控 CLI、主控 MCP 和本轮成员 MCP 共用请求定义。

mod keys;
mod mcp;

use crate::args::{text_arg, Args};
use crate::backend::{env, Backend, Remote};
use crate::output::Output;
use board_core::{BoardError, ErrorCode, Result};
use serde_json::{json, Map, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Query,
    Create,
    Team,
    Member,
}

#[derive(Clone, Copy)]
enum Kind {
    Text,
    Id,
    Ids,
    Bool,
}

#[derive(Clone, Copy)]
struct Field {
    name: &'static str,
    kind: Kind,
    required: bool,
}

const fn field(name: &'static str, kind: Kind) -> Field {
    Field { name, kind, required: true }
}

const fn optional(name: &'static str, kind: Kind) -> Field {
    Field { name, kind, required: false }
}

const MEMBER: Field = field("member", Kind::Text);
const TEXT: Field = field("text", Kind::Text);
const TASK: Field = field("task", Kind::Id);
const TEAM: Field = field("team", Kind::Id);
const HOST: Field = optional("host", Kind::Text);

struct Operation {
    name: &'static str,
    tool: &'static str,
    description: &'static str,
    scope: Scope,
    fields: &'static [Field],
}

macro_rules! controller_op {
    ($name:literal, $desc:literal, $scope:ident $(, $arg:expr)*) => {
        Operation {
            name: $name, tool: concat!("team_", $name), description: $desc,
            scope: Scope::$scope, fields: &[$($arg),*],
        }
    };
}

const OPERATIONS: &[Operation] = &[
    controller_op!("hosts", "列出在线机器、角色、模型、空位和已上报的额度", Query),
    controller_op!("profiles", "列出可用角色和模型", Query),
    controller_op!("create", "把一个新团队绑定到当前的主控会话", Create,
        field("name", Kind::Text), optional("harness", Kind::Text), optional("session", Kind::Text), HOST, optional("project", Kind::Text)),
    controller_op!("status", "查看团队、成员和任务的当前状态", Team, TEAM),
    controller_op!("spawn", "添加团队成员，可指定机器或由 Board 选机，代码任务用独立 worktree", Team,
        TEAM, MEMBER, field("profile", Kind::Text), HOST, optional("code", Kind::Bool)),
    controller_op!("remove", "移除团队成员", Team, TEAM, MEMBER),
    controller_op!("assign", "派给成员一个新任务，可关联项目/白板#ID", Team, TEAM, MEMBER, TEXT, optional("card", Kind::Text)),
    controller_op!("send", "给原成员补充要求、答复问题或安排返工", Team, TEAM, MEMBER, TEXT),
    controller_op!("stop", "停止成员正在执行的任务", Team, TEAM, MEMBER),
    controller_op!("accept", "验收待验收的任务", Team, TEAM, TASK),
    controller_op!("result", "读取任务结果和历轮执行记录", Team, TEAM, TASK),
    controller_op!("logs", "查看成员执行日志", Team, TEAM, MEMBER),
    controller_op!("inbox", "读取所有未确认的成员消息", Team, TEAM),
    controller_op!("ack", "按消息编号确认已处理的成员消息", Team, TEAM, field("ids", Kind::Ids)),
    controller_op!("close", "关闭团队，停止成员任务和监听", Team, TEAM),
    Operation { name: "report", tool: "report", description: "提交本轮结果供直属主控验收", scope: Scope::Member, fields: &[TEXT] },
    Operation { name: "ask_controller", tool: "ask_controller", description: "向直属主控提出问题或请求决策", scope: Scope::Member, fields: &[TEXT] },
    Operation { name: "send_message", tool: "send_message", description: "向直属主控发送进度消息", scope: Scope::Member, fields: &[TEXT] },
];

impl Field {
    fn schema(&self) -> Value {
        match self.kind {
            Kind::Text if self.name == "harness" => json!({ "type": "string", "enum": ["codex", "claude", "dsh"] }),
            Kind::Text => json!({ "type": "string" }),
            Kind::Id => json!({ "type": "integer", "minimum": 1 }),
            Kind::Ids => json!({ "type": "array", "minItems": 1, "items": { "type": "integer", "minimum": 1 } }),
            Kind::Bool => json!({ "type": "boolean" }),
        }
    }

    fn check(&self, value: &Value) -> Result<()> {
        let id = |value: &Value| value.as_i64().is_some_and(|id| id > 0);
        let valid = match self.kind {
            Kind::Text => value.as_str().is_some_and(|text| !text.trim().is_empty()),
            Kind::Id => id(value),
            Kind::Ids => value.as_array().is_some_and(|ids| !ids.is_empty() && ids.iter().all(id)),
            Kind::Bool => value.is_boolean(),
        };
        if !valid {
            return Err(BoardError::usage(format!("参数 {} 的值无效", self.name)));
        }
        Ok(())
    }

    fn flag(self) -> String {
        if self.name == "ids" { "--id".into() } else { format!("--{}", self.name) }
    }

    fn cli_value(self, args: &Args) -> Result<Option<Value>> {
        let flag = self.flag();
        let parse_id = |raw: &str| raw.parse::<i64>().map_err(|_| BoardError::usage(format!("{flag} 需要正整数")));
        let value = match self.kind {
            Kind::Text if self.name == "text" => text_arg(args, "--text", "--text-file")?.map(Value::String),
            Kind::Text => args.value(&flag).map(|raw| Value::String(raw.into())),
            Kind::Id => args.value(&flag).map(parse_id).transpose()?.map(Value::from),
            Kind::Ids => {
                let ids = args.all(&flag);
                if ids.is_empty() {
                    None
                } else {
                    Some(Value::from(ids.iter().map(|s| parse_id(s)).collect::<Result<Vec<_>>>()?))
                }
            }
            Kind::Bool => args.flag(&flag).then_some(Value::Bool(true)),
        };
        Ok(value)
    }
}

impl Operation {
    fn allows_flag(&self, flag: &str) -> bool {
        flag == "--json"
            || self.fields.iter().any(|field| field.flag() == flag || (field.name == "text" && flag == "--text-file"))
    }

    fn validate(&self, args: &Value) -> Result<()> {
        let args = args.as_object().ok_or_else(|| BoardError::usage("团队操作需要一个参数对象"))?;
        for key in args.keys() {
            if !self.fields.iter().any(|field| field.name == key) {
                return Err(BoardError::usage(format!("{} 不接受参数 {key}", self.name)));
            }
        }
        for field in self.fields {
            match args.get(field.name) {
                Some(value) => field.check(value)?,
                None if field.required => return Err(BoardError::usage(format!("{} 需要参数 {}", self.name, field.name))),
                None => {}
            }
        }
        Ok(())
    }

    fn tool_definition(&self, bound_team: Option<i64>) -> Value {
        let properties: Map<String, Value> = self.fields.iter().map(|field| {
            let schema = match bound_team {
                Some(team) if field.name == "team" => json!({ "type": "integer", "const": team, "default": team }),
                _ => field.schema(),
            };
            (field.name.to_string(), schema)
        }).collect();
        let required: Vec<_> = self.fields.iter()
            .filter(|field| field.required && !(bound_team.is_some() && field.name == "team"))
            .map(|field| field.name).collect();
        json!({
            "name": self.tool,
            "description": self.description,
            "inputSchema": { "type": "object", "properties": properties, "required": required, "additionalProperties": false },
        })
    }
}

enum Client {
    Controller(Option<i64>),
    Member(Remote),
}

impl Client {
    fn allows(&self, operation: &Operation) -> bool {
        match self {
            Self::Controller(Some(_)) => matches!(operation.scope, Scope::Query | Scope::Team),
            Self::Controller(None) => operation.scope != Scope::Member,
            Self::Member(_) => operation.scope == Scope::Member,
        }
    }

    fn tools(&self) -> Vec<Value> {
        let bound_team = match self {
            Self::Controller(team) => *team,
            Self::Member(_) => None,
        };
        OPERATIONS.iter().filter(|op| self.allows(op)).map(|op| op.tool_definition(bound_team)).collect()
    }

    fn tool(&self, name: &str) -> Option<&'static Operation> {
        OPERATIONS.iter().find(|op| self.allows(op) && op.tool == name)
    }

    fn execute(&self, operation: &Operation, mut args: Value) -> Result<Value> {
        if !self.allows(operation) {
            return Err(BoardError::code(ErrorCode::InvalidToken));
        }
        if let Self::Controller(Some(team)) = self {
            if operation.scope == Scope::Team {
                let data = args.as_object_mut().ok_or_else(|| BoardError::usage("团队操作需要一个参数对象"))?;
                if data.get("team").is_some_and(|id| id.as_i64() != Some(*team)) {
                    return Err(BoardError::code(ErrorCode::InvalidToken));
                }
                data.insert("team".into(), json!(team));
            }
        }
        operation.validate(&args)?;
        args["op"] = json!(operation.name);
        if let Self::Member(remote) = self {
            return remote.post("/api/team/member", args);
        }

        let mut backend = Backend::open()?;
        match operation.scope {
            Scope::Create => create(&mut backend, args),
            Scope::Team => {
                let team = args["team"].as_i64().unwrap();
                args["key"] = json!(keys::load(backend.remote().url(), team)?);
                backend.remote().post("/api/team", args)
            }
            Scope::Query => backend.remote().post("/api/team", args),
            Scope::Member => unreachable!("成员操作已按成员身份处理"),
        }
    }

    #[cfg(test)]
    fn test_member() -> Self {
        Self::Member(Remote::new("http://127.0.0.1:1", "test-key").unwrap())
    }
}

pub(crate) fn controller(team: i64) -> Result<(Remote, String)> {
    let backend = Backend::open()?;
    let remote = backend.remote();
    Ok((remote.clone(), keys::load(remote.url(), team)?))
}

fn harness_session(args: &Value) -> Result<(String, String)> {
    let codex = env("CODEX_THREAD_ID");
    let claude = env("CLAUDE_CODE_SESSION_ID").or_else(|| env("CLAUDE_SESSION_ID")).or_else(crate::team_listener::claude_session);
    let dsh = env("DSH_SESSION_ID");
    let harness = args["harness"].as_str().map(str::to_owned).or_else(|| env("BOARD_TEAM_HARNESS")).or_else(|| {
        match (codex.is_some(), claude.is_some(), dsh.is_some()) {
            (true, false, false) => Some("codex"),
            (false, true, false) => Some("claude"),
            (false, false, true) => Some("dsh"),
            _ => None,
        }.map(str::to_owned)
    }).ok_or_else(|| BoardError::usage("无法识别主控类型，请指定 --harness codex|claude|dsh"))?;
    let native_session = match harness.as_str() {
        "codex" => codex,
        "claude" => claude,
        "dsh" => dsh,
        _ => return Err(BoardError::usage("主控类型只能是 codex、claude 或 dsh")),
    };
    let session = args["session"].as_str().map(str::to_owned).or_else(|| env("BOARD_TEAM_SESSION")).or(native_session)
        .ok_or_else(|| BoardError::usage("无法识别主控会话，请指定 --session <会话标识>"))?;
    Ok((harness, session))
}

fn create(backend: &mut Backend, mut args: Value) -> Result<Value> {
    let (harness, session) = harness_session(&args)?;
    let host = args["host"].as_str().map(str::to_owned)
        .or_else(|| env("BOARD_TEAM_HOST")).or_else(|| env("BOARD_HOST")).or_else(crate::config::host_name);
    let host = match host {
        Some(host) => host,
        None => backend.my_host()?.map(|host| host.name)
            .or_else(|| sysinfo::System::host_name().ok().map(|name| board_core::hosts::host_name_from(&name)))
            .ok_or_else(|| BoardError::usage("无法识别主控机器，请指定 --host <机器名>"))?,
    };
    args["harness"] = json!(harness);
    args["session"] = json!(session);
    args["host"] = json!(host);
    let remote = backend.remote();
    let credential = keys::prepare()?;
    let mut response: Value = remote.post("/api/team", args)?;
    let team = response["team"].as_i64().filter(|id| *id > 0)
        .ok_or_else(|| BoardError::new(ErrorCode::Internal, "服务端未返回有效的团队 ID"))?;
    let key = response.as_object_mut().and_then(|data| data.remove("key"))
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or_else(|| BoardError::new(ErrorCode::Internal, format!("团队 #{team} 已创建，但服务端未返回控制凭据")))?;
    if let Err(error) = keys::save(credential, remote.url(), team, &key) {
        let closed: Result<Value> = remote.post("/api/team", json!({ "op": "close", "team": team, "key": key }));
        let state = if closed.is_ok() { "服务端已关闭该团队" } else { "无法关闭该团队" };
        return Err(BoardError::new(error.code, format!("无法保存团队 #{team} 的控制凭据，{state}：{}", error.message))
            .with_detail(json!({ "team": team })));
    }
    let listening = crate::team_listener::autostart(team, &harness, &session).map_err(|error| {
        BoardError::new(error.code, format!("团队 #{team} 已创建，启动监听失败：{}", error.message)).with_detail(json!({ "team": team }))
    })?;
    response["listening"] = json!(listening);
    Ok(response)
}

/// 成员 MCP 不读登录配置。任一成员变量已设置时拒绝启动主控 MCP。
pub(crate) fn mcp_command(args: &[String]) -> Result<()> {
    if args.len() != 1 {
        return Err(BoardError::usage("用法：board team mcp 或 board team member-mcp"));
    }
    let client = if args[0] == "member-mcp" {
        let url = env("BOARD_TEAM_URL").ok_or_else(|| BoardError::usage("成员 MCP 缺少 BOARD_TEAM_URL"))?;
        let key = env("BOARD_TEAM_KEY").ok_or_else(|| BoardError::code(ErrorCode::InvalidToken))?;
        Client::Member(Remote::new(&url, &key)?)
    } else {
        ensure_controller()?;
        let bound_team = std::env::var_os("BOARD_TEAM_ID").map(|id| {
            id.to_str().and_then(|id| id.parse::<i64>().ok()).filter(|id| *id > 0)
                .ok_or_else(|| BoardError::usage("BOARD_TEAM_ID 需要正整数"))
        }).transpose()?;
        Client::Controller(bound_team)
    };
    mcp::run(&client)
}

pub(crate) fn ensure_controller() -> Result<()> {
    if ["BOARD_TEAM_MEMBER", "BOARD_TEAM_KEY", "BOARD_TEAM_URL"].iter().any(|k| std::env::var_os(k).is_some()) {
        return Err(BoardError::code(ErrorCode::InvalidToken));
    }
    Ok(())
}

pub(crate) fn run(args: &Args, json_output: bool) -> Result<Output> {
    ensure_controller()?;
    let name = match args.pos.get(1).map(String::as_str) {
        None | Some("help") => return Ok(Output::Text(help())),
        Some(_) if args.flag("--help") || args.flag("-h") => return Ok(Output::Text(help())),
        Some(name) => name,
    };
    let operation = OPERATIONS.iter().find(|op| op.name == name && op.scope != Scope::Member)
        .ok_or_else(|| BoardError::usage(format!("未知团队命令「{name}」，运行 board team help 查看用法")))?;
    if args.pos.len() != 2 {
        return Err(BoardError::usage("团队命令用 --参数 指定选项，运行 board team help 查看用法"));
    }
    for flag in args.values.keys().chain(args.bools.iter()) {
        if !operation.allows_flag(flag) {
            return Err(BoardError::usage(format!("board team {name} 不接受 {flag}")));
        }
    }
    let mut data = Map::new();
    for field in operation.fields {
        if let Some(value) = field.cli_value(args)? {
            data.insert(field.name.into(), value);
        }
    }
    let response = Client::Controller(None).execute(operation, Value::Object(data))?;
    if json_output {
        Ok(Output::Json(response))
    } else {
        let text = serde_json::to_string_pretty(&response).map_err(|e| BoardError::new(ErrorCode::Internal, e.to_string()))?;
        Ok(Output::Text(format!("{text}\n")))
    }
}

fn help() -> String {
    let mut output = String::from("Board 团队\n\n");
    for op in OPERATIONS.iter().filter(|op| op.scope != Scope::Member) {
        output.push_str(&format!("  board team {}", op.name));
        for field in op.fields {
            let flag = field.flag();
            let example = match field.kind {
                Kind::Text if field.name == "text" => "--text <文字> | --text-file <路径或->".into(),
                Kind::Text => format!("{flag} <{}>", field.name),
                Kind::Id => format!("{flag} <ID>"),
                Kind::Ids => format!("{flag} <消息ID> [{flag} <消息ID>…]"),
                Kind::Bool => flag,
            };
            if field.required {
                output.push_str(&format!(" {example}"));
            } else {
                output.push_str(&format!(" [{example}]"));
            }
        }
        output.push_str(&format!("\n    {}\n", op.description));
    }
    output.push_str(concat!(
        "  board team listen --team <ID>\n    在前台监听通知并唤醒原主控会话\n",
        "  board team dsh --team <ID> --prompt <首轮任务>\n    由 Board 启动并监听 DSH 主控会话\n",
        "  board team mcp\n    主控 MCP 的 stdio 入口\n",
    ));
    output
}
