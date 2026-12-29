// SPDX-License-Identifier: Apache-2.0

//! Steps as loose JSON values. They go through text on purpose: the code
//! that reads and writes the file is there anyway, and serde would make all
//! of it once more for values, which is most of a megabyte.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// `what` as a value; null if it cannot be one.
pub fn value_of<T: Serialize>(what: &T) -> Value {
    let text = serde_json::to_vec(what).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

/// The other way; an error tells what is wrong, without a place in a text
/// that nobody has seen.
pub fn from_value<T: DeserializeOwned>(value: &Value) -> Result<T, String> {
    let text = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    serde_json::from_slice(&text).map_err(|e| {
        let text = e.to_string();
        let end = text.rfind(" at line ").unwrap_or(text.len());
        text[..end].to_owned()
    })
}
