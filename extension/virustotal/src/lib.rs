//! Standalone extension; all platform I/O goes through the generic Heresia service bus.
#![cfg_attr(not(target_arch = "wasm32"), forbid(unsafe_code))]

#[cfg(any(test, target_arch = "wasm32"))]
mod engine;
#[cfg(any(test, target_arch = "wasm32"))]
mod model;
#[cfg(any(test, target_arch = "wasm32"))]
mod wire;

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn heresia_plugin_main_v1() -> i32 {
    let mut guest = engine::Guest::default();
    use heresia_api::api::Capability;
    heresia_api::wasm::run_with_output(|event, out| {
        guest.on(event, &mut |emission| match emission {
            engine::Emission::Operation(operation) => out.send(operation),
            engine::Emission::CellsFrame(frame) => {
                out.send_frame(Capability::ProcessColumn, &frame)
            }
        })
    })
}

#[cfg(test)]
mod tests;
