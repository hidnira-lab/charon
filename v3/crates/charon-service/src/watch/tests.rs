use super::*;

fn snap(tun: bool, sig: &str) -> Snapshot {
    Snapshot {
        tun_present: tun,
        sig: sig.into(),
    }
}

fn look(w: &mut NetWatch, up: bool, tun: bool, sig: &str) -> Observed {
    w.observe(up, Some(&snap(tun, sig)))
}

#[test]
fn nothing_is_watched_unless_the_tunnel_is_up() {
    let mut w = NetWatch::default();
    assert_eq!(look(&mut w, false, false, "a"), Observed::Nothing);
    assert_eq!(look(&mut w, false, true, "b"), Observed::Nothing);
}

#[test]
fn the_first_look_after_a_connect_compares_with_nothing() {
    let mut w = NetWatch::default();
    assert_eq!(look(&mut w, true, true, "wifi"), Observed::Nothing);
    // Down and up again: the old signature must not count as a change.
    assert_eq!(look(&mut w, false, true, "wifi"), Observed::Nothing);
    assert_eq!(look(&mut w, true, true, "cable"), Observed::Nothing);
}

#[test]
fn a_changed_signature_is_a_network_change_once() {
    let mut w = NetWatch::default();
    look(&mut w, true, true, "wifi");
    assert_eq!(look(&mut w, true, true, "wifi"), Observed::Nothing);
    assert_eq!(
        look(&mut w, true, true, "wifi;cable"),
        Observed::NetworkChanged
    );
    assert_eq!(look(&mut w, true, true, "wifi;cable"), Observed::Nothing);
}

#[test]
fn a_missing_adapter_is_lost_every_time_it_is_seen_missing() {
    let mut w = NetWatch::default();
    look(&mut w, true, true, "wifi");
    assert_eq!(look(&mut w, true, false, "wifi"), Observed::TunLost);
    assert_eq!(look(&mut w, true, false, "wifi"), Observed::TunLost);
    // Back, with the same network: not a change, there is nothing to compare to.
    assert_eq!(look(&mut w, true, true, "wifi"), Observed::Nothing);
}

/// A look that failed says nothing: no lost adapter, no change, and the memory
/// of the last signature stays, so a real change after it is still seen.
#[test]
fn an_unreadable_network_says_nothing_and_changes_nothing() {
    let mut w = NetWatch::default();
    look(&mut w, true, true, "wifi");
    assert_eq!(w.observe(true, None), Observed::Nothing);
    assert_eq!(look(&mut w, true, true, "wifi"), Observed::Nothing);
    assert_eq!(w.observe(true, None), Observed::Nothing);
    assert_eq!(look(&mut w, true, true, "cable"), Observed::NetworkChanged);
}

/// An empty signature that was READ is real: every other adapter went down.
#[test]
fn every_other_adapter_going_down_is_a_change() {
    let mut w = NetWatch::default();
    look(&mut w, true, true, "wifi");
    assert_eq!(look(&mut w, true, true, ""), Observed::NetworkChanged);
}

#[cfg(windows)]
#[test]
fn the_real_network_can_be_read() {
    let s = win::snapshot("charon-test-no-such-adapter").expect("the adapters can be listed");
    assert!(!s.tun_present);
}

#[cfg(windows)]
#[test]
fn a_real_adapter_that_is_up_is_found_by_its_name_and_left_out_of_the_signature() {
    // Take any adapter that is up from the signature itself ("name:addr/n;..."),
    // then ask for it as the TUN: it must count as present and leave the signature.
    let all = win::snapshot("charon-test-no-such-adapter").unwrap();
    let name = all
        .sig
        .split(';')
        .next()
        .and_then(|a| a.split(':').next())
        .unwrap_or("");
    if name.is_empty() {
        eprintln!("skipped: no adapter is up");
        return;
    }
    let as_tun = win::snapshot(name).unwrap();
    assert!(as_tun.tun_present, "{name}");
    assert!(!as_tun.sig.contains(&format!("{name}:")), "{name}");
}
