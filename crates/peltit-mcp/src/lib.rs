// SPDX-License-Identifier: Apache-2.0

//! The Model Context Protocol, both ways: other programs use the tools of
//! PeltIt, and the assistant uses the tools of other programs.

mod client;
mod protocol;
mod server;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use peltit_ai::chat::Spec;
use peltit_secrets::{SecretId, SecretStore};
use peltit_settings::{Permit, Server, Settings};
use peltit_tools::assistant::Source;
use peltit_tools::{Call, Refusal};
use serde_json::Value;

pub use client::{Client, Fault, Target, Tool};
pub use server::serve;

/// The longest name of a tool that models take.
const NAME: usize = 64;

/// The secret of a server: its key, or the value of an environment variable.
pub fn secret(server: &Server, variable: Option<&str>) -> SecretId {
    SecretId::McpKey(match variable {
        Some(name) => format!("{}:{name}", server.id),
        // Bound to the host, so it cannot go to another one.
        None => {
            let host = peltit_ai::chat::host(&server.url).unwrap_or_default();
            format!("{}@{host}", server.id)
        }
    })
}

/// Joins a server with its secrets.
pub fn target(server: &Server, secrets: &dyn SecretStore, outside: bool) -> Target {
    let get = |variable| secrets.get(&secret(server, variable)).ok().flatten();
    let env = server.env.iter();
    Target {
        key: get(None).filter(|k| !k.is_empty()),
        env: env
            .filter_map(|name| Some((name.clone(), get(Some(name))?)))
            .collect(),
        outside,
        server: server.clone(),
    }
}

#[derive(Clone)]
struct Joined {
    /// What it was connected with. The permits may change without a new
    /// connection.
    server: Server,
    outside: bool,
    client: Arc<Client>,
}

/// The servers that are connected. They stay so until their settings change
/// or this is dropped.
#[derive(Default)]
pub struct Servers {
    joined: Mutex<BTreeMap<String, Joined>>,
}

fn same(a: &Server, b: &Server) -> bool {
    let plain = |s: &Server| Server {
        name: String::new(),
        tools: BTreeMap::new(),
        ..s.clone()
    };
    plain(a) == plain(b)
}

impl Servers {
    fn held(&self) -> MutexGuard<'_, BTreeMap<String, Joined>> {
        self.joined.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get(&self, id: &str) -> Option<Arc<Client>> {
        self.held().get(id).map(|j| Arc::clone(&j.client))
    }

    /// Lets go of a server, and of its program.
    pub fn drop_one(&self, id: &str) {
        let gone = self.held().remove(id);
        // It may take a moment to end, and nobody should wait for the lock.
        drop(gone);
    }

    /// Connects a server, unless it is connected already.
    pub fn join(
        &self,
        server: &Server,
        secrets: &dyn SecretStore,
        outside: bool,
        go_on: &(dyn Fn() -> bool + Sync),
    ) -> Result<Arc<Client>, Fault> {
        if let Some(joined) = self.held().get(&server.id)
            && same(&joined.server, server)
            && joined.outside == outside
        {
            return Ok(Arc::clone(&joined.client));
        }
        self.drop_one(&server.id);
        let client = Client::connect(&target(server, secrets, outside), go_on)?;
        let client = Arc::new(client);
        let joined = Joined {
            server: server.clone(),
            outside,
            client: Arc::clone(&client),
        };
        self.held().insert(server.id.clone(), joined);
        Ok(client)
    }

    /// Lets go of all that is off now or gone from the settings.
    pub fn tidy(&self, servers: &[Server]) {
        let mut all = self.held();
        let gone: Vec<String> = all.keys().cloned().collect();
        let gone = gone.into_iter().filter(|id| {
            let now = servers.iter().find(|s| s.id == *id && s.on);
            !now.is_some_and(|now| all.get(id).is_some_and(|j| same(&j.server, now)))
        });
        let gone: Vec<String> = gone.collect();
        let gone: Vec<_> = gone.iter().filter_map(|id| all.remove(id)).collect();
        drop(all);
        drop(gone);
    }
}

/// The tools of the servers that are on, for the assistant.
pub struct Remote {
    pub servers: Arc<Servers>,
    pub secrets: Arc<dyn SecretStore>,
    /// The settings as they are now.
    pub settings: Arc<dyn Fn() -> Settings + Send + Sync>,
}

/// The name that the model sees: `server__tool`, of letters it can take.
fn known_as(server: &Server, tool: &str) -> String {
    let plain = |text: &str| -> String {
        let to = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
        text.chars().map(to).collect()
    };
    let name = plain(&server.name);
    let name = if name.trim_matches('_').is_empty() {
        plain(&server.id)
    } else {
        name
    };
    let full = format!("{name:.24}__{}", plain(tool));
    if full.len() <= NAME {
        return full;
    }
    // Two long names must not become one.
    let sum = tool
        .bytes()
        .fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b.into()));
    format!("{full:.55}_{sum:08x}")
}

impl Remote {
    fn all(&self) -> Vec<(String, Server, Arc<Client>, Tool)> {
        let mut out: Vec<(String, Server, Arc<Client>, Tool)> = Vec::new();
        for server in (self.settings)().servers.into_iter().filter(|s| s.on) {
            let Some(client) = self.servers.get(&server.id) else {
                continue;
            };
            for tool in &client.tools {
                let permit = server.tools.get(&tool.name).copied().unwrap_or_default();
                let name = known_as(&server, &tool.name);
                if permit != Permit::Deny && !out.iter().any(|o| o.0 == name) {
                    out.push((name, server.clone(), Arc::clone(&client), tool.clone()));
                }
            }
        }
        out
    }

    /// The server and the tool behind a name, for the question to the user.
    pub fn behind(&self, name: &str) -> Option<(Server, String)> {
        let found = self.all().into_iter().find(|t| t.0 == name)?;
        Some((found.1, found.3.name))
    }
}

impl Source for Remote {
    fn specs(&self) -> Vec<Spec> {
        let all = self.all().into_iter();
        all.map(|(name, server, _, tool)| Spec {
            name,
            description: format!("From the server {}. {}", server.name, tool.description),
            schema: tool.schema,
        })
        .collect()
    }

    fn asks(&self, name: &str) -> bool {
        let found = self.behind(name);
        found.is_none_or(|(server, tool)| server.tools.get(&tool) != Some(&Permit::Allow))
    }

    fn call(&self, name: &str, arguments: &Value, call: &Call<'_>) -> Result<Value, Refusal> {
        let found = self.all().into_iter().find(|t| t.0 == name);
        let Some((_, server, client, tool)) = found else {
            return Err(Refusal::new("denied", "the user does not allow this tool"));
        };
        // A server that has ended is started anew for the next call. This
        // one is not repeated: it may have done its work already.
        client.call(&tool.name, arguments, call.go_on).map_err(|e| {
            if matches!(e, Fault::Gone(_)) {
                self.servers.drop_one(&server.id);
            }
            match e {
                Fault::Cancelled => Refusal::cancelled(),
                e => Refusal::new("server", e.to_string()),
            }
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
