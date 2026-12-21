//! MCP servers of running plugins (registry replaces the TS module-global Map).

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
pub struct PluginMcpRegistry {}

impl PluginMcpRegistry {
    pub fn set(&mut self, _id: &str, _server: PluginMcpServer) {
        todo!()
    }

    /// Whether anything was registered under `id`.
    pub fn remove(&mut self, _id: &str) -> bool {
        todo!()
    }

    /// Servers in id order (byte order; TS used localeCompare).
    pub fn servers(&self) -> Vec<PluginMcpServer> {
        todo!()
    }
}
