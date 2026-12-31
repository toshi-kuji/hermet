//! A small server for the Model Context Protocol over HTTP (revision 2026-07-28), with one tool that adds two numbers.
//! Hermet has no types for the protocol: the JSON-RPC messages are this file's.
//!
//! It shows what the protocol asks of an HTTP route: three request headers that are compared with the body, 202 for a
//! notification, and errors with 400 or 404 and a JSON-RPC body. It answers each request with JSON, streams nothing, and
//! was not tried with a client of the protocol.

use hermet::{context, Answer, ApiBody, Reject};
use serde_json::{json, Value};

const VERSION: &str = "2026-07-28";

#[derive(serde::Deserialize)]
struct Message {
    jsonrpc: Option<String>,
    /// Not there on a notification, which gets no answer
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

fn error(status: u16, id: Option<Value>, code: i32, message: &str, data: Value) -> Answer {
    Answer::json(
        status,
        &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message, "data": data } }),
    )
}

pub async fn answer(ctx: context::ProgramApi, body: ApiBody) -> Result<Answer, Reject> {
    let Ok(Message {
        jsonrpc,
        id,
        method,
        params,
    }) = body.json()
    else {
        return Ok(error(
            400,
            None,
            -32600,
            "Not a JSON-RPC message",
            Value::Null,
        ));
    };
    if jsonrpc.as_deref() != Some("2.0") {
        return Ok(error(
            400,
            id,
            -32600,
            "Not a JSON-RPC 2.0 message",
            Value::Null,
        ));
    }
    // Each header says again what the body says, for the servers on the way that read no body
    let version = params["_meta"]["io.modelcontextprotocol/protocolVersion"].as_str();
    let name = if method == "tools/call" {
        params["name"].as_str()
    } else {
        None
    };
    for (header, in_body) in [
        ("mcp-protocol-version", version),
        ("mcp-method", Some(method.as_str())),
        ("mcp-name", name),
    ] {
        if ctx.header(header)? != in_body {
            return Ok(error(
                400,
                id,
                -32020,
                "Header mismatch",
                json!({ "header": header }),
            ));
        }
    }
    if version != Some(VERSION) {
        return Ok(error(
            400,
            id,
            -32022,
            "Unsupported protocol version",
            json!({ "supported": [VERSION], "requested": version }),
        ));
    }
    if id.is_none() {
        return Ok(Answer::empty(202));
    }
    let result = match method.as_str() {
        "server/discover" => {
            json!({ "supportedVersions": [VERSION], "capabilities": { "tools": {} } })
        }
        "tools/list" => json!({ "tools": [{
            "name": "add",
            "description": "Adds two numbers",
            "inputSchema": { "type": "object", "properties": { "a": { "type": "number" }, "b": { "type": "number" } }, "required": ["a", "b"] },
        }] }),
        "tools/call" if name == Some("add") => {
            let input = |key: &str| params["arguments"][key].as_f64();
            match (input("a"), input("b")) {
                (Some(a), Some(b)) => {
                    json!({ "content": [{ "type": "text", "text": (a + b).to_string() }] })
                }
                _ => {
                    json!({ "content": [{ "type": "text", "text": "a and b must be numbers" }], "isError": true })
                }
            }
        }
        "tools/call" => {
            return Ok(error(
                400,
                id,
                -32602,
                "Unknown tool",
                json!({ "name": name }),
            ))
        }
        _ => {
            return Ok(error(
                404,
                id,
                -32601,
                "Method not found",
                json!({ "method": method }),
            ))
        }
    };
    Ok(Answer::json(
        200,
        &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
    ))
}
