//! Runs the PalmLite host without the Mac app, for working on the web client.
//!
//!     cargo run -p cmdpalm-core --example dev-host            # logs input
//!     cargo run -p cmdpalm-core --example dev-host -- --live  # really moves the pointer
//!
//! Set PALMLITE_NAME to change the Mac name shown on the phone.
//!
//! Then build the web client (`cd web && bun run build`) and open the printed
//! pairing link. The control channel only works over HTTPS: install the
//! certificate from the printed setup link first.

use std::sync::{Arc, Mutex};

use cmdpalm_core::api::{HostConfig, HostDelegate, HostEvent, LinkHost};
use cmdpalm_core::host::CoreHost;

struct Delegate {
    volume: Mutex<(f32, bool)>,
}

impl HostDelegate for Delegate {
    fn on_event(&self, event: HostEvent) {
        println!("event: {event:?}");
    }
    fn set_volume(&self, value: Option<f32>, muted: Option<bool>) {
        let mut volume = self.volume.lock().unwrap();
        if let Some(value) = value {
            volume.0 = value;
        }
        if let Some(muted) = muted {
            volume.1 = muted;
        }
        println!("volume: {volume:?}");
    }
}

fn main() {
    let live = std::env::args().any(|a| a == "--live");
    cmdpalm_core::init_logging(std::env::var("RUST_LOG").unwrap_or_else(|_| "info,cmdpalm::synth=info".into()));
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let data_dir = std::env::temp_dir().join("palmlite-dev-host");
    let config = HostConfig {
        port: std::env::var("PALMLITE_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8790),
        data_dir: data_dir.to_string_lossy().into(),
        web_root: root.join("web/dist").to_string_lossy().into(),
        host_name: String::new(),
        computer_name: std::env::var("PALMLITE_NAME").unwrap_or_else(|_| "Dev Host".into()),
        app_version: env!("CARGO_PKG_VERSION").into(),
        link_host: LinkHost::IpAddress,
    };
    let delegate = Arc::new(Delegate { volume: Mutex::new((0.5, false)) });
    let host = if live { CoreHost::new(config, delegate) } else { CoreHost::dry_run(config, delegate) };
    match host.start() {
        Ok(port) => {
            let info = host.pairing_info();
            println!("\nPalmLite dev host on port {port} ({})", if live { "LIVE input" } else { "dry run" });
            println!("  setup: {}\n  pair:  {}\n  CA:    {}\n", info.setup_link, info.link, info.ca_fingerprint);
        }
        Err(err) => {
            eprintln!("could not start: {err}");
            std::process::exit(1);
        }
    }
    loop {
        std::thread::park();
    }
}
