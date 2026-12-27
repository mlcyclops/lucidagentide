//! Port of `desktop/collab/net_addrs.test.ts`.
use lucid_relay_client::net_addrs::{
    BindAddress, BindKind, IpFamily, RawIface, classify_bind_addresses,
};

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "builds a `RawIface`, whose `internal` field is a bool"
)]
fn iface(address: &str, family: &str, internal: bool) -> RawIface {
    RawIface {
        address: address.into(),
        family: family.into(),
        internal,
    }
}

fn entry(name: &str, list: Vec<RawIface>) -> (String, Vec<RawIface>) {
    (name.into(), list)
}

fn find<'a>(list: &'a [BindAddress], address: &str) -> &'a BindAddress {
    list.iter()
        .find(|a| a.address == address)
        .expect("address present")
}

#[test]
fn ts_net_addrs_classifies_loopback_lan_vpn_cgnat_other_and_orders_them() {
    let list = classify_bind_addresses(&[
        entry("lo", vec![iface("127.0.0.1", "IPv4", true)]),
        entry("eth0", vec![iface("192.168.1.42", "IPv4", false)]),
        entry("wlan0", vec![iface("10.0.0.5", "IPv4", false)]),
        entry("tailscale0", vec![iface("100.101.102.103", "IPv4", false)]),
        entry("pub", vec![iface("203.0.113.7", "IPv4", false)]),
    ]);
    let got: Vec<(&str, BindKind)> = list.iter().map(|a| (a.address.as_str(), a.kind)).collect();
    assert_eq!(
        got,
        vec![
            ("127.0.0.1", BindKind::Loopback),
            ("10.0.0.5", BindKind::Lan),
            ("192.168.1.42", BindKind::Lan),
            ("100.101.102.103", BindKind::Vpn),
            ("203.0.113.7", BindKind::Other),
        ]
    );
    assert!(find(&list, "100.101.102.103").label.contains("Tailscale"));
    assert!(find(&list, "192.168.1.42").label.contains("LAN"));
}

#[test]
fn ts_net_addrs_treats_a_private_range_on_a_tunnel_interface_wireguard_as_vpn_not_lan() {
    let list = classify_bind_addresses(&[entry("wg0", vec![iface("10.8.0.2", "IPv4", false)])]);
    assert_eq!(list[0].kind, BindKind::Vpn);
    assert!(list[0].label.contains("tunnel"));
}

#[test]
fn ts_net_addrs_de_dupes_repeated_addresses_and_tolerates_numeric_ipv4_family_missing_entries() {
    let list = classify_bind_addresses(&[
        entry("a", vec![iface("192.168.0.9", "4", false)]),
        entry("b", vec![iface("192.168.0.9", "IPv4", false)]),
        entry("c", vec![]),
        entry("d", vec![iface("", "IPv4", false)]),
    ]);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].address, "192.168.0.9");
    assert_eq!(list[0].family, IpFamily::V4);
    assert_eq!(list[0].kind, BindKind::Lan);
}

#[test]
fn ts_net_addrs_labels_use_a_plain_hyphen_never_an_em_dash_p_remote_11_no_em_dashes_in_the_session_share_ui()
 {
    let list = classify_bind_addresses(&[
        entry("lo", vec![iface("127.0.0.1", "IPv4", true)]),
        entry("eth0", vec![iface("192.168.1.42", "IPv4", false)]),
        entry("tailscale0", vec![iface("100.101.102.103", "IPv4", false)]),
        entry("pub", vec![iface("203.0.113.7", "IPv4", false)]),
    ]);
    for a in &list {
        assert!(!a.label.contains('\u{2014}'), "{}", a.label);
    }
    assert_eq!(
        find(&list, "127.0.0.1").label,
        "127.0.0.1 - this machine only"
    );
}

#[test]
fn ts_net_addrs_marks_anything_internal_as_loopback_even_off_127_x_and_an_ipv6_link_local_as_lan() {
    let list = classify_bind_addresses(&[
        entry("lo6", vec![iface("::1", "IPv6", true)]),
        entry("ll", vec![iface("fe80::1", "IPv6", false)]),
    ]);
    assert_eq!(find(&list, "::1").kind, BindKind::Loopback);
    assert_eq!(find(&list, "fe80::1").kind, BindKind::Lan);
}
