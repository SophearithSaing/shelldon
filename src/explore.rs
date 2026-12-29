use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use shelldon::{
    model::PrKey,
    repository::{explore::Source, parse_pr},
};
use std::{
    ffi::OsString,
    io::{self, BufRead, Read, Write},
    num::NonZeroUsize,
};

const MAX_LINE: usize = 64 * 1024;
const DEFAULT_LIMIT: usize = 50;
const LEGACY_PROTOCOL: &str = "2024-11-05";

pub fn run(args: impl Iterator<Item = OsString>) -> Result<()> {
    let args: Vec<_> = args.collect();
    let [repo, number, head] = args.as_slice() else {
        bail!("Expected owner/repo, PR number, and full head object ID");
    };
    let (key, head) = scope(
        repo.to_str().context("Invalid GitHub repository")?,
        number.to_str().context("Invalid PR number")?,
        head.to_str().context("Invalid head object ID")?,
    )?;
    // Keep repository identity out of the protocol, and internal errors out of
    // model-visible output (Git errors can contain local paths or configuration).
    let source = Source::open(&key, head).ok();
    serve(io::stdin().lock(), io::stdout().lock(), source.as_ref())
}

fn scope<'a>(repo: &str, number: &str, head: &'a str) -> Result<(PrKey, &'a str)> {
    ensure!(
        repo == repo.trim() && repo.matches('/').count() == 1 && !repo.contains('#'),
        "Expected owner/repo"
    );
    ensure!(
        number.bytes().all(|b| b.is_ascii_digit()),
        "Invalid PR number"
    );
    let key =
        parse_pr(&format!("{repo}#{number}")).map_err(|_| anyhow::anyhow!("Invalid PR key"))?;
    ensure!(
        matches!(head.len(), 40 | 64) && head.bytes().all(|b| b.is_ascii_hexdigit()),
        "Expected a full head object ID"
    );
    Ok((key, head))
}

fn serve(mut input: impl BufRead, mut output: impl Write, source: Option<&Source>) -> Result<()> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if input
            .by_ref()
            .take((MAX_LINE + 1) as u64)
            .read_until(b'\n', &mut line)?
            == 0
        {
            return Ok(());
        }
        let reply = if line.len() > MAX_LINE {
            Some(error(&Value::Null, -32600, "Request line too large"))
        } else {
            match serde_json::from_slice(&line) {
                Ok(message) => respond(message, source),
                Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
            }
        };
        if let Some(reply) = reply {
            serde_json::to_writer(&mut output, &reply)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
        if line.len() > MAX_LINE && !line.ends_with(b"\n") {
            input.skip_until(b'\n')?;
        }
    }
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "error":{"code":code, "message":message}})
}

fn respond(request: Value, source: Option<&Source>) -> Option<Value> {
    let Some(method) = request.get("method").and_then(Value::as_str) else {
        return Some(error(&Value::Null, -32600, "Invalid request"));
    };
    let id = request.get("id");
    let params = request.get("params");
    if request["jsonrpc"] != "2.0"
        || id.is_some_and(|id| !(id.is_string() || id.is_i64() || id.is_u64()))
    {
        return Some(error(&Value::Null, -32600, "Invalid request"));
    }
    // This includes notifications/initialized. Notifications have no response.
    let id = id?;
    if params.is_some_and(|p| !(p.is_object() || p.is_array())) {
        return Some(error(id, -32602, "Invalid params"));
    }
    let result = match method {
        "initialize" => {
            let Some(version) = request["params"]["protocolVersion"].as_str() else {
                return Some(error(id, -32602, "Expected a protocol version"));
            };
            let version = match version {
                "2025-03-26" | "2025-06-18" | "2025-11-25" => version,
                _ => LEGACY_PROTOCOL,
            };
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "shelldon-repository-tools", "version": env!("CARGO_PKG_VERSION")}
            })
        }
        "ping" => json!({}),
        "tools/list" => tools(),
        "tools/call" => match call(&request["params"], source) {
            Ok(result) => result,
            Err(message) => return Some(error(id, -32602, message)),
        },
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0", "id":id, "result":result}))
}

fn tools() -> Value {
    let offset = json!({
        "type": "integer", "minimum": 0, "default": 0,
        "description": "Zero-based result offset."
    });
    let limit = json!({
        "type": "integer", "minimum": 1, "default": DEFAULT_LIMIT,
        "description": "Maximum number of results to return."
    });
    json!({"tools": [
        {
            "name": "list",
            "description": "List entries in a directory at the pinned PR head.",
            "inputSchema": {
                "type": "object", "additionalProperties": false,
                "properties": {
                    "path": {"type":"string", "description":"Repository-relative directory; omit for the root.", "default":""},
                    "offset": offset, "limit": limit
                }
            }
        },
        {
            "name": "read",
            "description": "Read lines of a file at the pinned PR head.",
            "inputSchema": {
                "type": "object", "additionalProperties": false, "required": ["path"],
                "properties": {
                    "path": {"type":"string", "description":"Repository-relative file path."},
                    "line": {"type":"integer", "minimum":1, "default":1, "description":"One-based starting line."},
                    "limit": limit
                }
            }
        },
        {
            "name": "search",
            "description": "Search for literal text in files at the pinned PR head.",
            "inputSchema": {
                "type": "object", "additionalProperties": false, "required": ["query"],
                "properties": {
                    "query": {"type":"string", "description":"Literal text to find, not a regular expression."},
                    "path": {"type":"string", "description":"Repository-relative file or directory; omit for the root.", "default":""},
                    "offset": offset, "limit": limit
                }
            }
        }
    ]})
}

fn default_limit() -> NonZeroUsize {
    NonZeroUsize::new(DEFAULT_LIMIT).unwrap()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    #[serde(default)]
    path: String,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_limit")]
    limit: NonZeroUsize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadFile {
    path: String,
    #[serde(default = "one")]
    line: NonZeroUsize,
    #[serde(default = "default_limit")]
    limit: NonZeroUsize,
}

fn one() -> NonZeroUsize {
    NonZeroUsize::MIN
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    query: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_limit")]
    limit: NonZeroUsize,
}

fn call(params: &Value, source: Option<&Source>) -> Result<Value, &'static str> {
    let empty = json!({});
    let args = params.get("arguments").unwrap_or(&empty);
    if !args.is_object() {
        return Err("Expected a tool arguments object");
    }
    let result = match params.get("name").and_then(Value::as_str) {
        Some("list") => {
            let args = List::deserialize(args).map_err(|_| "Invalid list arguments")?;
            source.map(|source| source.list(&args.path, args.offset, args.limit.get()))
        }
        Some("read") => {
            let args = ReadFile::deserialize(args).map_err(|_| "Invalid read arguments")?;
            source.map(|source| source.read(&args.path, args.line.get(), args.limit.get()))
        }
        Some("search") => {
            let args = Search::deserialize(args).map_err(|_| "Invalid search arguments")?;
            source
                .map(|source| source.search(&args.query, &args.path, args.offset, args.limit.get()))
        }
        Some(_) => return Err("Unknown tool"),
        None => return Err("Expected a tool name"),
    };
    let (text, is_error) = match result {
        Some(Ok(text)) => (text, false),
        Some(Err(_)) => (
            "Unable to explore the pinned snapshot with those arguments.".into(),
            true,
        ),
        None => (
            "The pinned repository snapshot is unavailable.".into(),
            true,
        ),
    };
    Ok(json!({"content":[{"type":"text", "text": text}], "isError": is_error}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transcript(input: &[u8]) -> Result<Vec<Value>> {
        let mut output = Vec::new();
        serve(input, &mut output, None)?;
        let output = String::from_utf8(output)?;
        assert!(output.ends_with('\n'));
        Ok(output
            .lines()
            .map(serde_json::from_str)
            .collect::<serde_json::Result<_>>()?)
    }

    #[test]
    fn scope_requires_an_exact_pr_and_full_head() -> Result<()> {
        let oid = "abcd".repeat(10);
        let (key, head) = scope("SomeOwner/SomeRepo", "123", &oid)?;
        assert_eq!(key, parse_pr("someowner/somerepo#123")?);
        assert_eq!(head, oid);
        for (repo, number, head) in [
            ("https://github.com/a/b/pull/7", "1", oid.as_str()),
            ("a/b#7", "1", &oid),
            ("a/b", "0", &oid),
            ("a/b", "1", "abcd"),
            ("a/b", "1", "HEAD"),
        ] {
            assert!(scope(repo, number, head).is_err());
        }
        Ok(())
    }

    #[test]
    fn legacy_stdio_protocol_and_errors() -> Result<()> {
        let output = transcript(
            br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":"ping","method":"ping"}
{"jsonrpc":"2.0","id":3,"method":"tools/list"}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"other"}}
{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"list","arguments":{"head":"HEAD"}}}
{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"read","arguments":{"path":"a","line":0}}}
{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"list","arguments":[]}}
{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"list"}}
{"jsonrpc":"2.0","id":9,"method":"resources/list"}
"#,
        )?;
        assert_eq!(output.len(), 9);
        assert_eq!(output[0]["result"]["protocolVersion"], LEGACY_PROTOCOL);
        assert_eq!(output[1]["id"], "ping");
        assert_eq!(output[1]["result"], json!({}));
        let tools = output[2]["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 3);
        assert_eq!(tools[0]["name"], "list");
        assert_eq!(tools[1]["name"], "read");
        assert_eq!(tools[1]["inputSchema"]["required"], json!(["path"]));
        assert_eq!(tools[2]["name"], "search");
        assert_eq!(tools[2]["inputSchema"]["required"], json!(["query"]));
        for response in &output[3..7] {
            assert_eq!(response["error"]["code"], -32602);
        }
        assert_eq!(output[7]["result"]["isError"], true);
        assert_eq!(output[8]["error"]["code"], -32601);
        Ok(())
    }

    #[test]
    fn malformed_and_oversize_frames_do_not_desynchronize_stdio() -> Result<()> {
        let mut input = vec![b' '; MAX_LINE + 9];
        input.extend_from_slice(
            b"{\"jsonrpc\":\"2.0\",\"method\":\"ping\"}\nnot json\n[]\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n",
        );
        let output = transcript(&input)?;
        assert_eq!(output.len(), 4);
        assert_eq!(output[0]["error"]["message"], "Request line too large");
        assert_eq!(output[1]["error"]["code"], -32700);
        assert_eq!(output[2]["error"]["code"], -32600);
        assert_eq!(output[3]["result"], json!({}));
        Ok(())
    }
}
