//! Dedicated STA icon worker: decodes shell icons to premultiplied RGBA8 buffers.

use crossbeam_channel::{Receiver, Sender, bounded, select};
use shell_state::{DiagnosticEvent, ErrorCode, IconBitmap, IconKey, IconRequest};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Soft deadline after which slow icon extraction logs `E_WIN32_ICON_TIMEOUT`.
pub const ICON_SOFT_DEADLINE_MS: u64 = 500;

/// Handle to the icon worker thread; dropping it stops and joins the worker.
pub struct IconWorker {
    stop_tx: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl IconWorker {
    /// Spawns the icon worker thread.
    pub fn spawn(
        icon_req_rx: Receiver<IconRequest>,
        icon_res_tx: Sender<IconBitmap>,
        diag_tx: Sender<DiagnosticEvent>,
    ) -> Self {
        let (stop_tx, stop_rx) = bounded::<()>(1);
        let thread = thread::Builder::new()
            .name("winshell-icons".to_string())
            .spawn(move || worker_loop(icon_req_rx, icon_res_tx, diag_tx, stop_rx))
            .ok();
        Self { stop_tx, thread }
    }
}

impl Drop for IconWorker {
    fn drop(&mut self) {
        let _ = self.stop_tx.try_send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn worker_loop(
    icon_req_rx: Receiver<IconRequest>,
    icon_res_tx: Sender<IconBitmap>,
    diag_tx: Sender<DiagnosticEvent>,
    stop_rx: Receiver<()>,
) {
    // STA is required by the shell / GDI icon APIs used below.
    let _apartment = match windows_core::init_sta() {
        Ok(apartment) => apartment,
        Err(error) => {
            let _ = diag_tx.try_send(DiagnosticEvent::now(
                ErrorCode::EWin32ComInit,
                format!("init_sta failed on icon worker thread: {error}"),
                "icons",
            ));
            return;
        }
    };

    loop {
        let request = select! {
            recv(stop_rx) -> _ => return,
            recv(icon_req_rx) -> message => match message {
                Ok(request) => request,
                Err(_) => return,
            },
        };

        let started = Instant::now();
        let bitmap = unsafe { extract_icon_rgba(&request.path, request.key, request.size_px) };
        let elapsed = started.elapsed();
        if elapsed > Duration::from_millis(ICON_SOFT_DEADLINE_MS) {
            let _ = diag_tx.try_send(DiagnosticEvent::now(
                ErrorCode::EWin32IconTimeout,
                format!(
                    "Icon extraction for '{}' took {} ms (soft deadline {} ms)",
                    request.path,
                    elapsed.as_millis(),
                    ICON_SOFT_DEADLINE_MS
                ),
                request.path.to_string(),
            ));
        }

        if let Some(bitmap) = bitmap
            && icon_res_tx.try_send(bitmap).is_err()
        {
            tracing::warn!(
                code = %ErrorCode::EWin32IconTimeout,
                "Icon response queue is full; dropping icon for '{}'",
                request.path
            );
        }
    }
}

struct IconHandleGuard(windows::Win32::UI::WindowsAndMessaging::HICON);

impl Drop for IconHandleGuard {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(self.0);
            }
        }
    }
}

struct GdiObjectGuard(windows::Win32::Graphics::Gdi::HGDIOBJ);

impl GdiObjectGuard {
    fn new(handle: windows::Win32::Graphics::Gdi::HGDIOBJ) -> Self {
        Self(handle)
    }

    fn is_null(&self) -> bool {
        self.0.0.is_null()
    }

    fn handle(&self) -> windows::Win32::Graphics::Gdi::HGDIOBJ {
        self.0
    }
}

impl Drop for GdiObjectGuard {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::DeleteObject(self.0);
            }
        }
    }
}

struct MemoryDcGuard(windows::Win32::Graphics::Gdi::HDC);

impl Drop for MemoryDcGuard {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::DeleteDC(self.0);
            }
        }
    }
}

/// Extracts an icon for `path` and converts it to premultiplied RGBA8.
unsafe fn extract_icon_rgba(path: &str, key: IconKey, size_px: u32) -> Option<IconBitmap> {
    use core::ffi::c_void;
    use std::mem::size_of;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS,
        GetDIBits, GetObjectW, HGDIOBJ,
    };
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows::Win32::UI::Shell::{
        SHFILEINFOW, SHGFI_FLAGS, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SMALLICON, SHGetFileInfoW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};
    use windows::core::PCWSTR;

    let wide_path: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let size_flag = if size_px <= 16 {
        SHGFI_SMALLICON
    } else {
        SHGFI_LARGEICON
    };
    let flags = SHGFI_FLAGS(SHGFI_ICON.0 | size_flag.0);

    let mut info = SHFILEINFOW::default();
    let result = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide_path.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    if result == 0 || info.hIcon.0.is_null() {
        return None;
    }
    let _icon_guard = IconHandleGuard(info.hIcon);

    let mut icon_info = ICONINFO::default();
    unsafe { GetIconInfo(info.hIcon, &mut icon_info) }.ok()?;
    // Both bitmaps returned by GetIconInfo must be deleted by the caller.
    let _mask_guard = GdiObjectGuard::new(HGDIOBJ(icon_info.hbmMask.0));
    let color_guard = GdiObjectGuard::new(HGDIOBJ(icon_info.hbmColor.0));
    if color_guard.is_null() {
        return None;
    }

    let mut bitmap = BITMAP::default();
    let got = unsafe {
        GetObjectW(
            color_guard.handle(),
            size_of::<BITMAP>() as i32,
            Some(&mut bitmap as *mut BITMAP as *mut c_void),
        )
    };
    if got == 0 || bitmap.bmWidth <= 0 || bitmap.bmHeight <= 0 {
        return None;
    }
    let width = bitmap.bmWidth;
    let height = bitmap.bmHeight;
    if width > 512 || height > 512 {
        return None;
    }

    let hdc = MemoryDcGuard(unsafe { CreateCompatibleDC(None) });
    if hdc.0.0.is_null() {
        return None;
    }

    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        ..Default::default()
    };

    let pixel_count = (width as usize).checked_mul(height as usize)?;
    let mut pixels = vec![0u8; pixel_count.checked_mul(4)?];
    let lines = unsafe {
        GetDIBits(
            hdc.0,
            icon_info.hbmColor,
            0,
            height as u32,
            Some(pixels.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    if lines == 0 {
        return None;
    }

    // BGRA -> premultiplied RGBA. If the source bitmap carries no alpha channel at all
    // (every alpha byte is zero), treat it as fully opaque.
    let has_alpha = pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 0);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let blue = pixel[0];
        let green = pixel[1];
        let red = pixel[2];
        if has_alpha {
            let alpha = pixel[3];
            if alpha == 255 {
                pixel[0] = red;
                pixel[1] = green;
                pixel[2] = blue;
            } else {
                let a = u16::from(alpha);
                pixel[0] = ((u16::from(red) * a + 127) / 255) as u8;
                pixel[1] = ((u16::from(green) * a + 127) / 255) as u8;
                pixel[2] = ((u16::from(blue) * a + 127) / 255) as u8;
            }
        } else {
            pixel[0] = red;
            pixel[1] = green;
            pixel[2] = blue;
            pixel[3] = 255;
        }
    }
    Some(IconBitmap {
        key,
        width: width as u32,
        height: height as u32,
        rgba: Arc::from(pixels.into_boxed_slice()),
    })
}
