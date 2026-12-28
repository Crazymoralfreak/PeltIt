// SPDX-License-Identifier: Apache-2.0

//! The messages of the protocol, for its two eras: since 2026-07-28 every
//! request says by itself who asks and by which revision; before it a
//! conversation began with `initialize`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

pub const MODERN: &str = "2026-07-28";
/// The revisions that begin with `initialize`, the newest first.
pub const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const HEADER_MISMATCH: i64 = -32020;
pub const MISSING_CAPABILITY: i64 = -32021;
pub const UNSUPPORTED_VERSION: i64 = -32022;

pub const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
pub const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
const CLIENT_KEY: &str = "io.modelcontextprotocol/clientInfo";
pub const SERVER_KEY: &str = "io.modelcontextprotocol/serverInfo";

pub fn supported() -> Vec<&'static str> {
    std::iter::once(MODERN).chain(LEGACY).collect()
}

pub fn request(id: u64, method: &str, params: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

pub fn notification(method: &str, params: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

pub fn response(id: &Value, result: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub fn failure(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

pub fn me() -> Value {
    json!({ "name": "PeltIt", "version": env!("CARGO_PKG_VERSION") })
}

/// Says in the request itself who asks.
pub fn signed(mut params: Value) -> Value {
    params["_meta"] = json!({
        VERSION_KEY: MODERN,
        CLIENT_KEY: me(),
        CAPABILITIES_KEY: {},
    });
    params
}

/// A value for an HTTP header: as it is, or wrapped if it would not pass.
pub fn header(text: &str) -> String {
    let plain = text.bytes().all(|b| (0x20..0x7f).contains(&b));
    if plain && text.trim() == text && !text.starts_with("=?base64?") {
        text.to_owned()
    } else {
        format!("=?base64?{}?=", STANDARD.encode(text))
    }
}

/// The headers that a tool wants with its arguments.
pub fn wanted(schema: &Value, arguments: &Value) -> Vec<(String, String)> {
    let fields = schema["properties"].as_object().into_iter().flatten();
    let of = |(field, about): (&String, &Value)| {
        let name = about["x-mcp-header"].as_str()?;
        let sound = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
        if name.is_empty() || !name.bytes().all(sound) {
            return None;
        }
        let value = match arguments.get(field)? {
            Value::String(text) => header(text),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => return None,
        };
        Some((format!("Mcp-Param-{name}"), value))
    };
    fields.filter_map(of).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_carry_any_text() {
        assert_eq!(header("bake_maps"), "bake_maps");
        assert_eq!(header("меч"), "=?base64?0LzQtdGH?=");
        assert_eq!(header("a\r\nEvil: 1"), "=?base64?YQ0KRXZpbDogMQ==?=");
        assert!(header(" a").starts_with("=?base64?"));
        assert!(header("=?base64?x?=").starts_with("=?base64?PT"));
        let schema = json!({ "properties": {
            "region": { "x-mcp-header": "Region" },
            "other": { "x-mcp-header": "Other" },
            "bad": { "x-mcp-header": "a: b" },
            "plain": {},
        } });
        let given = json!({ "region": "eu", "bad": 1, "plain": 2 });
        let region = ("Mcp-Param-Region".to_owned(), "eu".to_owned());
        assert_eq!(wanted(&schema, &given), [region]);
    }
}
