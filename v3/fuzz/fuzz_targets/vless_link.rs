//! Any pasted text: never a panic, and a server that passes validation always
//! builds into an Xray config.
#![no_main]

use charon_core::import::{parse_vless_link, parse_xray_json};
use charon_core::proto::Config;
use charon_core::xrayconfig::{Options, build, validate_config};

libfuzzer_sys::fuzz_target!(|text: &str| {
    let parsed = if text.trim_start().starts_with('{') {
        parse_xray_json(text, "SRV-01")
    } else {
        parse_vless_link(text, "SRV-01")
    };
    let Ok(server) = parsed else {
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
