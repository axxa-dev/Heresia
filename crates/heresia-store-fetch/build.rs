#[path = "../../build-support/program_identity.rs"]
mod program_identity;

fn main() {
    program_identity::write(&[program_identity::Program {
        name: "heresia-store-fetch",
        description: "Heresia store and update download helper",
        mac_role: Some("store-fetch"),
        window_icon: false,
    }]);
}
