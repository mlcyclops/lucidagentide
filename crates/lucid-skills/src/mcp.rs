//! MCP servers of running plugins (registry replaces the TS module-global Map).

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvVar {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginMcpServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<EnvVar>,
}

#[derive(Debug, Default)]
pub struct PluginMcpRegistry {
    registered: BTreeMap<String, PluginMcpServer>,
}

impl PluginMcpRegistry {
    pub fn set(&mut self, id: &str, server: PluginMcpServer) {
        self.registered.insert(id.to_string(), server);
    }

    /// Whether anything was registered under `id`.
    pub fn remove(&mut self, id: &str) -> bool {
        self.registered.remove(id).is_some()
    }

    /// Servers in id order (byte order; TS used localeCompare).
    pub fn servers(&self) -> Vec<PluginMcpServer> {
        self.registered.values().cloned().collect()
    }
}
