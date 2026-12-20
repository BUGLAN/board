//! MCP 的 stdio 传输：一行一条 JSON-RPC 消息，标准输出只写协议。

use super::Client;
use board_core::{BoardError, ErrorCode, Result};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub(super) fn run(client: &Client) -> Result<()> {
    serve(client, io::stdin().lock(), io::stdout().lock())
        .map_err(|e| BoardError::new(ErrorCode::Internal, format!("团队 MCP 的标准输入输出断开：{e}")))
}

fn serve(client: &Client, input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if let Some(response) = message(client, &line) {
            serde_json::to_writer(&mut output, &response)?;
            writeln!(output)?;
            output.flush()?;
        }
    }
    Ok(())
}

fn rpc_error(id: &Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn message(client: &Client, line: &str) -> Option<Value> {
    let Ok(request) = serde_json::from_str::<Value>(line) else {
        return Some(rpc_error(&Value::Null, -32700, "无法解析 JSON"));
    };
    let id = &request["id"];
    let method = request["method"].as_str();
    if request["jsonrpc"] != "2.0" || method.is_none() || !(id.is_null() || id.is_number() || id.is_string()) {
        return Some(rpc_error(&Value::Null, -32600, "无效的 JSON-RPC 请求"));
    }
    // 通知没有 id，不回复，也不通过通知执行工具。
    let id = request.get("id")?;
    if id.is_null() {
        return Some(rpc_error(&Value::Null, -32600, "请求需要 id"));
    }
    let params = &request["params"];
    let result = match method? {
        "initialize" => {
            let Some(version) = params["protocolVersion"].as_str() else {
                return Some(rpc_error(id, -32602, "initialize 需要 protocolVersion"));
            };
            let version = if VERSIONS.contains(&version) { version } else { VERSIONS[0] };
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "board-team", "version": env!("CARGO_PKG_VERSION") }
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": client.tools() }),
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return Some(rpc_error(id, -32602, "tools/call 需要工具名称"));
            };
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Some(rpc_error(id, -32602, "arguments 需要是对象"));
            }
            let Some(operation) = client.tool(name) else {
                return Some(rpc_error(id, -32602, "未知的工具"));
            };
            match client.execute(operation, args) {
                Ok(value) => json!({ "content": [{ "type": "text", "text": value.to_string() }] }),
                Err(error) => {
                    let data = json!({ "code": error.code, "message": error.message, "detail": error.detail });
                    json!({ "isError": true, "content": [{ "type": "text", "text": data.to_string() }] })
                }
            }
        }
        _ => return Some(rpc_error(id, -32601, "未知的方法")),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_tools_are_the_only_tools_exposed_or_callable() {
        let client = Client::test_member();
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\"}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":\"list\",\"method\":\"tools/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"team_spawn\"}}\n",
        );
        let mut output = Vec::new();
        serve(&client, input.as_bytes(), &mut output).unwrap();
        let replies: Vec<Value> = String::from_utf8(output).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(replies.len(), 3);
        assert_eq!(replies[0]["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(replies[1]["id"], "list");
        let tools = replies[1]["result"]["tools"].as_array().unwrap();
        assert!(!tools.is_empty());
        assert!(tools.iter().all(|tool| tool["name"] != "team_spawn"));
        assert_eq!(replies[2]["error"]["code"], -32602);
    }
}
