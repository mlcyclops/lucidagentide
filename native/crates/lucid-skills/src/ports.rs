//! The loopback port range plugins live in.

use url::Url;

/// First port of the plugin range.
pub const PLUGIN_PORT_MIN: u16 = 47100;
/// Last port of the plugin range.
pub const PLUGIN_PORT_MAX: u16 = 47899;

/// The plugin origin of `url` (http on localhost or 127.0.0.1, a port in the plugin range), or `None`.
pub fn plugin_origin(url: &str) -> Option<String> {
    let u = Url::parse(url).ok()?;
    if u.scheme() != "http" || !matches!(u.host_str()?, "localhost" | "127.0.0.1") {
        return None;
    }
    // JS `Number(u.port)`: a default or absent port is "" which is 0, out of range.
    let port = u.port()?;
    (PLUGIN_PORT_MIN..=PLUGIN_PORT_MAX)
        .contains(&port)
        .then(|| u.origin().ascii_serialization())
}
