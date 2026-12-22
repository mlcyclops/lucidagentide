//! MCP servers of running plugins (registry replaces the TS module-global Map).

use std::collections::BTreeMap;

#[derive(Clone, PartialEq, Eq)]
pub struct EnvVar {
    pub name: String,
    pub value: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PluginMcpServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<EnvVar>,
}

#[derive(Default)]
pub struct PluginMcpRegistry {
    registered: BTreeMap<String, PluginMcpServer>,
}

impl std::fmt::Debug for EnvVar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnvVar")
            .field("name", &self.name)
            .field("value", &"<redacted>")
            .finish()
    }
}

// env values are redacted by EnvVar's Debug.
impl std::fmt::Debug for PluginMcpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginMcpServer")
            .field("name", &self.name)
            .field("command", &self.command)
            .field("args", &self.args)
            .field("env", &self.env)
            .finish()
    }
}

impl std::fmt::Debug for PluginMcpRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginMcpRegistry")
            .field("registered", &self.registered)
            .finish()
    }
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
