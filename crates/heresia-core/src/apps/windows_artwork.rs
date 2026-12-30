use crate::{ApplicationIcon, ProcessKey};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
            DeleteObject, GdiFlush, SelectObject,
        },
        UI::Shell::ExtractIconExW,
        UI::WindowsAndMessaging::{
            CopyIcon, DI_NORMAL, DestroyIcon, DrawIconEx, EnumWindows, GCLP_HICON, GCLP_HICONSM,
            GW_OWNER, GWL_EXSTYLE, GetClassLongPtrW, GetShellWindow, GetWindow, GetWindowLongPtrW,
            GetWindowTextW, GetWindowThreadProcessId, HICON, ICON_SMALL2, IsWindowVisible,
            SMTO_ABORTIFHUNG, SMTO_BLOCK, SMTO_ERRORONEXIT, SendMessageTimeoutW, WM_GETICON,
            WS_EX_TOOLWINDOW,
        },
    },
    core::BOOL,
};

pub(super) struct Window {
    handle: usize,
    pub(super) title: String,
}

type Windows = HashMap<u32, Vec<Window>>;

pub(super) fn visible_windows() -> Option<Windows> {
    struct Scan {
        shell: HWND,
        windows: Windows,
    }
    unsafe extern "system" fn visit(window: HWND, parameter: LPARAM) -> BOOL {
        // SAFETY: EnumWindows passes a live HWND and calls synchronously while Scan is borrowed.
        unsafe {
            let scan = &mut *(parameter as *mut Scan);
            if window == scan.shell
                || IsWindowVisible(window) == 0
                || !GetWindow(window, GW_OWNER).is_null()
                || GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_TOOLWINDOW as isize != 0
            {
                return 1;
            }
            let mut cloaked = 0_u32;
            if DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED as u32,
                (&mut cloaked as *mut u32).cast(),
                size_of::<u32>() as u32,
            ) >= 0
                && cloaked != 0
            {
                return 1;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(window, &mut pid);
            if pid == 0 {
                return 1;
            }
            let title = if pid == std::process::id() {
                // GetWindowTextW messages windows of this process synchronously.
                // Never allow the sampler to wait on the UI thread.
                String::new()
            } else {
                let mut buffer = [0; 193];
                let len = GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32);
                let title = String::from_utf16_lossy(&buffer[..(len.max(0) as usize).min(192)]);
                let title = title.trim();
                if title.is_empty() {
                    return 1;
                }
                title.chars().filter(|c| !c.is_control()).collect()
            };
            scan.windows.entry(pid).or_default().push(Window {
                handle: window as usize,
                title,
            });
        }
        1
    }
    // SAFETY: the shell handle is only compared, and the callback does not retain the Scan.
    let (mut scan, ok) = unsafe {
        let mut scan = Scan {
            shell: GetShellWindow(),
            windows: HashMap::new(),
        };
        let ok = EnumWindows(Some(visit), &mut scan as *mut Scan as LPARAM);
        (scan, ok)
    };
    for views in scan.windows.values_mut() {
        views.sort_unstable_by_key(|view| view.handle);
    }
    (ok != 0).then_some(scan.windows)
}

#[derive(Default)]
pub(super) struct Cache(HashMap<ProcessKey, Cached>);

struct Cached {
    window: usize,
    retry_at: Instant,
    icon: Option<ApplicationIcon>,
}

impl Cache {
    pub(super) fn collect(
        &mut self,
        owners: &[ProcessKey],
        windows: &Windows,
    ) -> HashMap<ProcessKey, ApplicationIcon> {
        let now = Instant::now();
        let mut budget = 4;
        self.0.retain(|key, value| {
            owners.binary_search(key).is_ok()
                && windows
                    .get(&key.pid)
                    .is_some_and(|views| views.iter().any(|view| view.handle == value.window))
        });
        let mut icons = HashMap::new();
        for &key in owners {
            let Some(views) = windows.get(&key.pid) else {
                continue;
            };
            if budget != 0 && self.0.get(&key).is_none_or(|saved| now >= saved.retry_at) {
                budget -= 1;
                let window = views[0].handle;
                let icon = read_icon(window as HWND, key.pid);
                let retry_at = now + Duration::from_secs(if icon.is_some() { 30 } else { 5 });
                self.0.insert(
                    key,
                    Cached {
                        window,
                        retry_at,
                        icon,
                    },
                );
            }
            if let Some(icon) = self.0.get(&key).and_then(|saved| saved.icon.as_ref()) {
                icons.insert(key, icon.clone());
            }
        }
        icons
    }
}

const SIZE: usize = 32;
const SIDE: i32 = SIZE as i32;
const BYTES: usize = SIZE * SIZE * 4;

fn read_icon(window: HWND, expected_pid: u32) -> Option<ApplicationIcon> {
    // SAFETY: Win32 tolerates invalidated window and icon handles by returning failure. The message is
    // a standard read-only query with a short timeout. Only our copied HICON is ever destroyed.
    let image = unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        if pid != expected_pid {
            return None;
        }
        let mut found = 0;
        if SendMessageTimeoutW(
            window,
            WM_GETICON,
            ICON_SMALL2 as usize,
            0,
            SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            12,
            &mut found,
        ) == 0
        {
            found = 0;
        }
        if found == 0 {
            found = GetClassLongPtrW(window, GCLP_HICONSM);
        }
        if found == 0 {
            found = GetClassLongPtrW(window, GCLP_HICON);
        }
        if found == 0 {
            return None;
        }
        let owned = CopyIcon(found as HICON);
        if owned.is_null() {
            return None;
        }
        let result = rasterize(owned);
        DestroyIcon(owned);
        result?
    };
    encode(&image)
}

/// The icon at `index` in a program or an icon file.
pub(crate) fn file_icon(path: &Path, index: i32) -> Option<ApplicationIcon> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut icon: HICON = ptr::null_mut();
    // SAFETY: the path ends in zero and outlives the call, which writes at most the one handle asked for. That handle is
    // ours, and is destroyed once.
    let image = unsafe {
        ExtractIconExW(path.as_ptr(), index, &mut icon, ptr::null_mut(), 1);
        if icon.is_null() {
            return None;
        }
        let image = rasterize(icon);
        DestroyIcon(icon);
        image?
    };
    encode(&image)
}

fn encode(image: &[u8; BYTES]) -> Option<ApplicationIcon> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, SIZE as u32, SIZE as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().ok()?.write_image_data(image).ok()?;
    }
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    Some(ApplicationIcon {
        uri: format!("win32-icon:{:016x}.png", hash.finish()),
        bytes: bytes.into(),
    })
}

fn rasterize(icon: HICON) -> Option<[u8; BYTES]> {
    // SAFETY: a top-down, 32-bit DIB owns exactly BYTES writable bytes here. Its bitmap is
    // restored before deletion. GdiFlush completes drawing before CPU access to that memory.
    unsafe {
        let dc = CreateCompatibleDC(ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of_val(&info.bmiHeader) as u32;
        info.bmiHeader.biWidth = SIDE;
        info.bmiHeader.biHeight = -SIDE;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut bits = ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        let old = if bitmap.is_null() || bits.is_null() {
            ptr::null_mut()
        } else {
            SelectObject(dc, bitmap)
        };
        let result = if old.is_null() || old as usize == usize::MAX {
            None
        } else {
            let pixels = bits.cast::<[u8; BYTES]>();
            let draw = |bg| {
                pixels.write([bg; BYTES]);
                let ok = DrawIconEx(dc, 0, 0, icon, SIDE, SIDE, 0, ptr::null_mut(), DI_NORMAL);
                let flushed = GdiFlush();
                (ok != 0 && flushed != 0).then(|| pixels.read())
            };
            let data = draw(0)
                .zip(draw(255))
                .and_then(|(black, white)| recover_rgba(&black, &white));
            SelectObject(dc, old);
            data
        };
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
        result
    }
}

// Draw over both backgrounds to preserve transparency for alpha and legacy mask-based icons.
// GDI gives BGR on a 32-bit DIB; its fourth byte is not part of this calculation.
fn recover_rgba(black: &[u8; BYTES], white: &[u8; BYTES]) -> Option<[u8; BYTES]> {
    let mut result = [0; BYTES];
    let mut visible = false;
    for ((dst, b), w) in result
        .chunks_exact_mut(4)
        .zip(black.chunks_exact(4))
        .zip(white.chunks_exact(4))
    {
        let transparency = (0..3).map(|i| w[i].saturating_sub(b[i])).max().unwrap_or(0);
        let alpha = 255 - transparency;
        if alpha == 0 {
            continue;
        }
        visible = true;
        let straight =
            |v| ((u16::from(v) * 255 + u16::from(alpha) / 2) / u16::from(alpha)).min(255) as u8;
        dst.copy_from_slice(&[straight(b[2]), straight(b[1]), straight(b[0]), alpha]);
    }
    visible.then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gdi_color_icon_preserves_both_alpha_and_channel_order() {
        let mut black = [0; BYTES];
        let mut white = [255; BYTES];
        black[..8].copy_from_slice(&[15, 30, 60, 0, 51, 0, 102, 0]);
        white[..8].copy_from_slice(&[15, 30, 60, 0, 179, 128, 230, 0]);
        let rgba = recover_rgba(&black, &white).unwrap();
        assert_eq!(
            &rgba[..12],
            &[60, 30, 15, 255, 205, 0, 102, 127, 0, 0, 0, 0]
        );
        assert!(recover_rgba(&[0; BYTES], &[255; BYTES]).is_none());
    }
}
