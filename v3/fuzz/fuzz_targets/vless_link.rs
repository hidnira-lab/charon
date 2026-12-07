//! Any pasted text: never a panic, and a server that passes validation always
//! builds into an Xray config.
#![no_main]

use charon_core::import::parse_vless_link;
use charon_core::proto::Config;
use charon_core::xrayconfig::{Options, build, validate_config};

libfuzzer_sys::fuzz_target!(|link: &str| {
    let Ok(server) = parse_vless_link(link, "SRV-01") else {
        return;
    };
    assert!((1..=65535).contains(&server.port));
    let config = Config {
        servers: vec![server],
        chosen_server_id: "SRV-01".into(),
        ..Default::default()
    };
    if validate_config(&config, false).is_empty() {
        build(&config.servers[0], &config, &Options::default()).expect("a valid server builds");
    }
});
