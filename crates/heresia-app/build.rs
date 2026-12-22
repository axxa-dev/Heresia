#[path = "../../build-support/program_identity.rs"]
mod program_identity;

use program_identity::{Program, write};

fn main() {
    write(&[
        Program {
            name: "heresia",
            description: "Heresia system monitor and command line",
            mac_role: Some("monitor"),
            window_icon: true,
        },
        Program {
            name: "heresia-wasm-host",
            description: "Heresia WebAssembly extension host",
            mac_role: Some("wasm-host"),
            window_icon: false,
        },
        Program {
            name: "heresia-wasm-canvas-host",
            description: "Heresia isolated canvas extension host",
            mac_role: Some("wasm-canvas-host"),
            window_icon: false,
        },
        Program {
            name: "heresia-native-host",
            description: "Heresia native extension host",
            mac_role: Some("native-host"),
            window_icon: false,
        },
        Program {
            name: "heresia-open-key",
            description: "Heresia shortcut activation helper",
            mac_role: None,
            window_icon: false,
        },
    ]);
}
