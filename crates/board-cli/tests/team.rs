//! 从 CLI 创建团队，在 stdio MCP 派工，再从 CLI 读取任务与收件箱。
mod common;

use common::{board_stdin, start, Server};
use serde_json::{json, Value};

fn post(server: &Server, token: &str, path: &str, body: Value) -> Value {
    let mut response = ureq::post(format!("{}{path}", server.url))
        .header("authorization", format!("Bearer {token}"))
        .send_json(body)
        .unwrap_or_else(|error| panic!("{path}：{error}"));
    response.body_mut().read_json().unwrap()
}

fn rpc(server: &Server, env: &[(&str, String)], mode: &str, requests: &[Value]) -> Vec<Value> {
    let init = json!({"jsonrpc":"2.0", "id":0, "method":"initialize", "params":{"protocolVersion":"2025-11-25"}});
    let mut input = format!("{init}\n");
    for request in requests {
        input.push_str(&format!("{request}\n"));
    }
    let run = board_stdin(&server.home, env, &["team", mode], Some(&input));
    assert_eq!(run.code, 0, "{}{}", run.out, run.err);
    let replies: Vec<Value> = run.out.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(replies.len(), requests.len() + 1);
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-11-25");
    replies.into_iter().skip(1).collect()
}

fn call(id: i64, name: &str, arguments: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}})
}

fn tool_data(reply: &Value) -> Value {
    let result = &reply["result"];
    assert_ne!(result["isError"], true, "{reply}");
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{reply}"))).unwrap()
}

#[test]
fn cli_and_mcp_share_the_team_and_member_only_reports_to_controller() {
    let server = start();
    let token = {
        let mut store = board_core::Store::open(&server.db).unwrap();
        let role = board_core::profiles::Profile { name: "检查".into(), agent: "claude".into(), ..Default::default() };
        let now = board_core::now_ms();
        store.write(now, board_core::Origin::ui(None), |w| w.profile_put(&role, "test")).unwrap();
        board_server::auth::create_token_for(store.conn(), "worker", Some("worker"), now).unwrap().1
    };
    let heartbeat = json!({
        "name":"worker", "instance":"instance", "teams":true, "chats":[],
        "agents":[{"id":"claude","name":"Claude Code","version":"2.1","found":true}],
    });
    post(&server, &token, "/api/hosts/worker/beat", heartbeat.clone());

    let env = server.env();
    let created = server.raw(&env, &[
        "team", "create", "--name", "环境检查", "--harness", "dsh", "--session", "team-cli-test",
        "--host", "controller", "--json",
    ]);
    assert_eq!(created.code, 0, "{}{}", created.out, created.err);
    let created = created.json();
    assert!(created.get("key").is_none());
    let team = created["team"].as_i64().unwrap();
    let team_arg = team.to_string();

    let mut bound = env.clone();
    bound.push(("BOARD_TEAM_ID", team_arg.clone()));
    let reply = rpc(&server, &bound, "mcp", &[
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        call(2, "team_spawn", json!({"member":"worker-1", "profile":"检查"})),
        call(3, "team_assign", json!({"member":"worker-1","text":"检查工作目录"})),
        call(4, "team_status", json!({"team":team + 1})),
    ]);
    let tools = reply[0]["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|tool| tool["name"] == "team_assign"));
    assert!(!tools.iter().any(|tool| tool["name"] == "team_create" || tool["name"] == "report"));
    assert_eq!(tool_data(&reply[1])["member"], "worker-1");
    let task_id = tool_data(&reply[2])["task"].as_i64().unwrap().to_string();
    assert_eq!(reply[3]["result"]["isError"], true);

    let work = post(&server, &token, "/api/hosts/worker/beat", heartbeat);
    let round = work["teams"][0]["id"].as_i64().unwrap_or_else(|| panic!("{work}"));
    let started = post(&server, &token, &format!("/api/hosts/worker/team/{round}/begin"), json!({"instance":"instance"}));
    let member_key = started["key"].as_str().unwrap();
    let mut member_env = env.clone();
    member_env.push(("BOARD_TEAM_URL", server.url.clone()));
    member_env.push(("BOARD_TEAM_KEY", member_key.into()));
    let reply = rpc(&server, &member_env, "member-mcp", &[
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        call(2, "team_spawn", json!({"member":"other"})),
        call(3, "send_message", json!({"text":"越权消息", "team":team + 1})),
        call(4, "report", json!({"text":"已检查工作目录"})),
    ]);
    let tools = reply[0]["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["report", "ask_controller", "send_message"]);
    assert_eq!(reply[1]["error"]["code"], -32602);
    assert_eq!(reply[2]["result"]["isError"], true);
    tool_data(&reply[3]);

    let inbox = || server.raw(&env, &["team", "inbox", "--team", &team_arg, "--json"]).json();
    assert_eq!(inbox()["messages"], json!([]), "成员声明已完成后，须等日志和最终输出一起落库");
    post(&server, &token, &format!("/api/hosts/worker/team/{round}/report"), json!({
        "instance":"instance", "acp":"member-session", "cwd":"worker-cwd", "idle":"end_turn",
        "output":"检查工作目录的完整结果", "lines":["检查完成"],
    }));
    let result = server.raw(&env, &["team", "result", "--team", &team_arg, "--task", &task_id, "--json"]);
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert_eq!(result.json()["rounds"][0]["output"], "检查工作目录的完整结果");
    let message_id = inbox()["messages"][0]["id"].as_i64().unwrap().to_string();
    let ack = server.raw(&env, &["team", "ack", "--team", &team_arg, "--id", &message_id, "--json"]);
    assert_eq!(ack.code, 0, "{}{}", ack.out, ack.err);
    assert_eq!(inbox()["messages"], json!([]));
}
