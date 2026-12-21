//! The loopback port range plugins live in.

pub const PLUGIN_PORT_MIN: u16 = 47100;
pub const PLUGIN_PORT_MAX: u16 = 47899;

pub fn plugin_origin(_url: &str) -> Option<String> {
    todo!()
}
