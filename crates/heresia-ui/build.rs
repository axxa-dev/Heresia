#[path = "../../build-support/program_identity.rs"]
mod program_identity;

fn main() {
    program_identity::write(&[program_identity::Program {
        name: "heresia-ui",
        description: "Heresia workbench",
        mac_role: None,
        window_icon: true,
    }]);
}
