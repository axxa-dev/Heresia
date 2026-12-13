//! ProcessHandleInformation exposes metadata without duplicating handles or issuing
//! potentially blocking object-name queries. ABI reference:
//! https://github.com/winsiderss/phnt/blob/190fbb00f1d3f541441ee0bc6f220ee9eff5e64a/ntpsapi.h
use crate::DetailEntry;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Entry {
    value: usize,
    handle_count: usize,
    pointer_count: usize,
    granted_access: u32,
    object_type: u32,
    attributes: u32,
    reserved: u32,
}

#[cfg(windows)]
pub(crate) fn query(
    handle: windows_sys::Win32::Foundation::HANDLE,
) -> Result<(Vec<DetailEntry>, bool), String> {
    use windows_sys::{
        Wdk::System::Threading::{NtQueryInformationProcess, ProcessHandleInformation},
        Win32::Foundation::{STATUS_BUFFER_TOO_SMALL, STATUS_INFO_LENGTH_MISMATCH},
    };
    const MAX_BYTES: usize = 16 * 1024 * 1024;
    let mut buffer = vec![0_usize; 4096];
    for _ in 0..8 {
        let size = std::mem::size_of_val(buffer.as_slice());
        let mut returned = 0_u32;
        // SAFETY: caller owns a live process query handle; this aligned writable
        // buffer remains alive throughout the synchronous metadata query.
        let status = unsafe {
            NtQueryInformationProcess(
                handle,
                ProcessHandleInformation,
                buffer.as_mut_ptr().cast(),
                size as u32,
                &mut returned,
            )
        };
        if status >= 0 {
            return decode(
                &buffer,
                if returned == 0 {
                    size
                } else {
                    returned as usize
                },
            );
        }
        if status != STATUS_INFO_LENGTH_MISMATCH && status != STATUS_BUFFER_TOO_SMALL {
            return Err("Native handle snapshot is unavailable or access was denied.".into());
        }
        let next = (returned as usize).max(size.saturating_mul(2));
        if next > MAX_BYTES {
            return Err("Handle snapshot exceeded the safety limit.".into());
        }
        buffer.resize(next.div_ceil(std::mem::size_of::<usize>()), 0);
    }
    Err("Handle table changed too quickly; refresh to retry.".into())
}

fn decode(buffer: &[usize], used: usize) -> Result<(Vec<DetailEntry>, bool), String> {
    let header = 2 * std::mem::size_of::<usize>();
    let stride = std::mem::size_of::<Entry>();
    if used < header || used > std::mem::size_of_val(buffer) {
        return Err("Invalid handle snapshot length.".into());
    }
    let count = buffer[0];
    if count > (used - header) / stride {
        return Err("Incomplete handle snapshot.".into());
    }
    let mut rows = Vec::with_capacity(count.min(4096));
    for index in 0..count.min(4096) {
        // SAFETY: header and complete entry count were checked against the live
        // buffer above. read_unaligned also supports captured test snapshots.
        let entry = unsafe {
            buffer
                .as_ptr()
                .cast::<u8>()
                .add(header + index * stride)
                .cast::<Entry>()
                .read_unaligned()
        };
        rows.push(DetailEntry {
            name: format!("Handle 0x{:X}", entry.value),
            value: format!(
                "Type #{} · access 0x{:08X} · handles {} · references {} · flags 0x{:X}",
                entry.object_type,
                entry.granted_access,
                entry.handle_count,
                entry.pointer_count,
                entry.attributes
            ),
        });
    }
    Ok((rows, count > 4096))
}

#[cfg(windows)]
pub(crate) fn summary(pid: u32) -> Result<(Vec<DetailEntry>, bool), String> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            GetProcessHandleCount, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    };
    // SAFETY: read-only access to the selected process, no inherited handle.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return Err("Process handle information is inaccessible.".into());
    }
    let mut count = 0;
    // SAFETY: live process handle and valid count output; closed exactly once.
    let ok = unsafe {
        let ok = GetProcessHandleCount(handle, &mut count);
        CloseHandle(handle);
        ok
    };
    if ok == 0 {
        return Err("Cannot query the process handle count.".into());
    }
    Ok((
        vec![DetailEntry {
            name: "Open handles · summary only".into(),
            value: format!("{count} total · individual entries inaccessible"),
        }],
        false,
    ))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_actual_pointer_width_layout_and_rejects_unbounded_counts() {
        assert_eq!(
            std::mem::size_of::<Entry>(),
            3 * std::mem::size_of::<usize>() + 16
        );
        let size = 2 * std::mem::size_of::<usize>() + std::mem::size_of::<Entry>();
        let mut buffer = vec![0_usize; size / std::mem::size_of::<usize>()];
        buffer[0] = 1;
        let entry = Entry {
            value: 0x42,
            object_type: 7,
            granted_access: 0x1000,
            handle_count: 1,
            pointer_count: 3,
            ..Entry::default()
        };
        // SAFETY: storage is aligned and contains exactly one full entry after its header.
        unsafe {
            buffer.as_mut_ptr().add(2).cast::<Entry>().write(entry);
        }
        let (rows, truncated) = decode(&buffer, size).unwrap();
        assert!(!truncated);
        assert_eq!(rows[0].name, "Handle 0x42");
        assert!(rows[0].value.contains("Type #7 · access 0x00001000"));
        assert!(rows[0].value.contains("handles 1 · references 3"));
        buffer[0] = usize::MAX;
        assert!(decode(&buffer, size).is_err());
        assert!(decode(&buffer, size + 1).is_err());
        assert!(decode(&[], 0).is_err());
    }

    #[test]
    fn caps_exported_rows_but_reports_truncation() {
        let size = 2 * std::mem::size_of::<usize>() + 4097 * std::mem::size_of::<Entry>();
        let mut buffer = vec![0_usize; size / std::mem::size_of::<usize>()];
        buffer[0] = 4097;
        let (rows, truncated) = decode(&buffer, size).unwrap();
        assert_eq!(rows.len(), 4096);
        assert!(truncated);
    }
}
