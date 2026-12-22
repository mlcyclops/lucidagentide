//! MCP servers of running plugins (registry replaces the TS module-global Map).

use std::collections::BTreeMap;

/// One environment variable passed to a plugin MCP server.
#[derive(Clone, PartialEq, Eq)]
pub struct EnvVar {
    /// Variable name.
    pub name: String,
    /// Variable value (redacted in `Debug`).
    pub value: String,
}

/// An MCP server a running plugin exposes.
#[derive(Clone, PartialEq, Eq)]
pub struct PluginMcpServer {
    /// Server name.
    pub name: String,
    /// Executable to launch.
    pub command: String,
    /// Launch arguments.
    pub args: Vec<String>,
    /// Environment for the process.
    pub env: Vec<EnvVar>,
}

/// Registry of plugin MCP servers keyed by plugin id.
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
    /// Registers `server` under `id`, replacing any earlier one.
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
