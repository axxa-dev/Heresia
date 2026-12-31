use crate::{Frames, MAX_EVENT_FRAME_BYTES, MAX_OPERATION_FRAME_BYTES};
use std::{
    fs::File,
    io::{BufRead, Read, Write},
    path::Path,
};
use wasmi::{
    Caller, Config, EnforcedLimits, Engine, Error, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder,
};

const MAX_MODULE_BYTES: usize = 8 * 1024 * 1024;
const MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;
const TURN_FUEL: u64 = 20_000_000;

struct Session<R, W> {
    host: Frames<R, W>,
    limits: StoreLimits,
    memory: Option<Memory>,
}

pub(crate) fn run<R: BufRead, W: Write>(
    path: &Path,
    frames: Frames<R, W>,
) -> Result<(), &'static str> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| {
            file.take(MAX_MODULE_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|_| "could not read WASM plugin module")?;
    run_module(&bytes, frames).map_err(|_| "WASM plugin module rejected or trapped")
}

fn run_module<R: BufRead, W: Write>(bytes: &[u8], frames: Frames<R, W>) -> Result<(), Error> {
    if bytes.len() > MAX_MODULE_BYTES {
        return Err(Error::new("module size limit"));
    }
    let mut config = Config::default();
    config
        .consume_fuel(true)
        .set_max_stack_height(16 * 1024)
        .set_max_recursion_depth(256)
        .allow_start_fn(false)
        .enforced_limits(EnforcedLimits::strict());
    let engine = Engine::new(&config);
    let module = Module::new(&engine, bytes)?;
    let limits = StoreLimitsBuilder::new()
        .memory_size(MAX_MEMORY_BYTES)
        .table_elements(4096)
        .instances(1)
        .memories(1)
        .tables(1)
        .build();
    let mut store = Store::new(
        &engine,
        Session {
            host: frames,
            limits,
            memory: None,
        },
    );
    store.limiter(|session| &mut session.limits);
    store.set_fuel(TURN_FUEL)?;
    let mut linker = Linker::new(&engine);
    linker.func_wrap(
        "heresia_v1",
        "receive",
        |mut caller: Caller<'_, Session<R, W>>,
         pointer: i32,
         capacity: i32|
         -> Result<i32, Error> {
            let (offset, capacity) = bounds(pointer, capacity, MAX_EVENT_FRAME_BYTES)?;
            if capacity == 0 {
                return Err(Error::new("empty receive buffer"));
            }
            let memory = caller
                .data()
                .memory
                .ok_or_else(|| Error::new("missing guest memory"))?;
            let (memory, session) = memory.data_and_store_mut(&mut caller);
            let target = memory
                .get_mut(offset..offset + capacity)
                .ok_or_else(|| Error::new("receive outside guest memory"))?;
            let size = session
                .host
                .receive_into(target)
                .map_err(|_| Error::new("receive failed"))?;
            // Only a real event renews compute. EOF does not create an unbounded guest loop.
            if size > 0 {
                caller.set_fuel(TURN_FUEL)?;
            }
            Ok(size)
        },
    )?;
    linker.func_wrap(
        "heresia_v1",
        "send",
        |mut caller: Caller<'_, Session<R, W>>, pointer: i32, size: i32| -> Result<i32, Error> {
            let (offset, size) = bounds(pointer, size, MAX_OPERATION_FRAME_BYTES - 1)?;
            let remaining = caller
                .get_fuel()?
                .checked_sub(64 + size as u64)
                .ok_or_else(|| Error::new("send fuel limit"))?;
            caller.set_fuel(remaining)?;
            let memory = caller
                .data()
                .memory
                .ok_or_else(|| Error::new("missing guest memory"))?;
            let (memory, session) = memory.data_and_store_mut(&mut caller);
            let payload = memory
                .get(offset..offset + size)
                .ok_or_else(|| Error::new("send outside guest memory"))?;
            session
                .host
                .send(payload)
                .map_err(|_| Error::new("send failed"))?;
            Ok(0)
        },
    )?;
    let instance = linker.instantiate_and_start(&mut store, &module)?;
    store.data_mut().memory = Some(
        instance
            .get_memory(&store, "memory")
            .ok_or_else(|| Error::new("missing guest memory"))?,
    );
    let entry = instance.get_typed_func::<(), i32>(&store, "heresia_plugin_main_v1")?;
    match entry.call(&mut store, ())? {
        0 => Ok(()),
        _ => Err(Error::new("wasm entry returned failure")),
    }
}

fn bounds(pointer: i32, len: i32, limit: usize) -> Result<(usize, usize), Error> {
    match (usize::try_from(pointer), usize::try_from(len)) {
        (Ok(offset), Ok(len)) if len <= limit => Ok((offset, len)),
        _ => Err(Error::new("invalid guest buffer")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_wasm_worker_can_import_a_private_broker() {
        let module = wat::parse_str(
            r#"(module
                (import "private_host_v1" "call"
                    (func (param i32 i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "heresia_plugin_main_v1") (result i32) i32.const 0))"#,
        )
        .unwrap();
        assert!(run_module(&module, Frames::new(&[][..], Vec::new())).is_err());
    }

    #[test]
    fn enters_module_and_transfers_exact_payloads() {
        let module = wat::parse_str(
            r#"(module
            (import "heresia_v1" "receive" (func $receive (param i32 i32) (result i32)))
            (import "heresia_v1" "send" (func $send (param i32 i32) (result i32)))
            (memory (export "memory") 8)
            (func (export "heresia_plugin_main_v1") (result i32)
                i32.const 0 i32.const 524288 call $receive
                i32.const 3 i32.ne if unreachable end
                i32.const 0 i32.const 3 call $send drop
                i32.const 0 i32.const 524288 call $receive
                i32.const 0 i32.ne
            ))"#,
        )
        .unwrap();
        let mut output = Vec::new();
        run_module(&module, Frames::new(b"123\n".as_slice(), &mut output)).unwrap();
        assert_eq!(output, b"123\n");
    }

    #[test]
    fn guest_can_retry_and_receive_a_two_mib_service_reply() {
        let mut event =
            br#"{"event":"service","delivery":{"kind":"reply","id":1,"result":{"Ok":{"body":""#
                .to_vec();
        event.extend(std::iter::repeat_n(b'X', 2 * 1024 * 1024));
        event.extend_from_slice(b"\"}}}}\n");
        let size = event.len() - 1;
        let module = wat::parse_str(format!(
            r#"(module
            (import "heresia_v1" "receive" (func $receive (param i32 i32) (result i32)))
            (memory (export "memory") 34)
            (func (export "heresia_plugin_main_v1") (result i32)
                i32.const 0 i32.const 524288 call $receive
                i32.const {need} i32.ne if unreachable end
                i32.const 0 i32.const {size} call $receive
                i32.const {size} i32.ne if unreachable end
                i32.const {last} i32.load8_u i32.const 125 i32.ne if unreachable end
                i32.const 0 i32.const 1 call $receive
            ))"#,
            need = -(size as i32 + 1),
            last = size - 1
        ))
        .unwrap();
        assert!(run_module(&module, Frames::new(event.as_slice(), Vec::new())).is_ok());
    }

    #[test]
    fn refuses_system_imports_start_functions_and_excessive_memory() {
        for source in [
            r#"(module
                (import "wasi_snapshot_preview1" "sched_yield" (func (result i32)))
                (memory (export "memory") 1)
                (func (export "heresia_plugin_main_v1") (result i32) i32.const 0))"#,
            r#"(module
                (func $init) (start $init)
                (memory (export "memory") 1)
                (func (export "heresia_plugin_main_v1") (result i32) i32.const 0))"#,
            r#"(module
                (memory (export "memory") 1025)
                (func (export "heresia_plugin_main_v1") (result i32) i32.const 0))"#,
        ] {
            let module = wat::parse_str(source).unwrap();
            assert!(run_module(&module, Frames::new(&[][..], Vec::new())).is_err());
        }
    }

    #[test]
    fn eof_never_refills_fuel() {
        let module = wat::parse_str(
            r#"(module
            (import "heresia_v1" "receive" (func $receive (param i32 i32) (result i32)))
            (memory (export "memory") 8)
            (func (export "heresia_plugin_main_v1") (result i32)
                (loop $again i32.const 0 i32.const 524288 call $receive drop br $again)
                unreachable))"#,
        )
        .unwrap();
        let error = run_module(&module, Frames::new(&[][..], Vec::new())).unwrap_err();
        assert_eq!(error.as_trap_code(), Some(wasmi::TrapCode::OutOfFuel));
    }

    #[test]
    fn rejects_out_of_bounds_before_reading_host_input() {
        let module = wat::parse_str(
            r#"(module
            (import "heresia_v1" "receive" (func $receive (param i32 i32) (result i32)))
            (memory (export "memory") 8)
            (func (export "heresia_plugin_main_v1") (result i32)
                i32.const 1 i32.const 524288 call $receive))"#,
        )
        .unwrap();
        let mut input = b"123\n".as_slice();
        assert!(run_module(&module, Frames::new(&mut input, Vec::new())).is_err());
        assert_eq!(input, b"123\n");
    }
}
