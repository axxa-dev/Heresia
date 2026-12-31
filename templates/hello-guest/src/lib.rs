//! A minimal guest that contributes one native settings section after permission review.
#![cfg(any(test, target_family = "wasm"))]

use heresia_api::api::{Event, Item, Node, Operation, Placement};

#[cfg(target_family = "wasm")]
#[unsafe(no_mangle)]
pub extern "C" fn heresia_plugin_main_v1() -> i32 {
    heresia_api::wasm::run(|event, emit| {
        if let Some(operation) = on_event(event) {
            emit(operation);
        }
    })
}

fn on_event(event: Event) -> Option<Operation> {
    if let Event::Permissions {
        active: true,
        granted,
        ..
    } = event
    {
        let operation = Operation::Upsert {
            item: Item {
                id: "hello".into(),
                placement: Placement::SettingsSection,
                title: "Hello guest".into(),
                elements: vec![Node::Text {
                    text: "Hello from a WASM guest.".into(),
                    tone: None,
                    weak: false,
                    mono: false,
                }],
                side: None,
                views: vec![],
                order: 0,
                width: None,
                height: None,
                attach: None,
            },
        };
        return operation.allowed_by(&granted).then_some(operation);
    }
    None
}

#[test]
fn a_settings_section_requires_a_live_grant() {
    use heresia_api::api::{Capability, Manifest};
    let manifest = Manifest::parse(include_str!("../heresia-plugin.toml")).unwrap();
    let permissions = |active, granted| Event::Permissions {
        active,
        granted,
        revoked: Default::default(),
    };
    assert!(on_event(permissions(true, Default::default())).is_none());
    assert!(on_event(permissions(true, [Capability::Status].into())).is_none());
    assert!(on_event(permissions(false, [Capability::SettingsSection].into())).is_none());
    assert!(matches!(
        on_event(permissions(
            true,
            manifest.capabilities.into_iter().collect()
        )),
        Some(Operation::Upsert {
            item: Item {
                placement: Placement::SettingsSection,
                ..
            }
        })
    ));
}
