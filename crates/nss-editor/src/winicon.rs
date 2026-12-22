//! Reads an icon out of an `.exe`/`.dll`/`.ico` as RGBA pixels. Read-only: nothing is executed or
//! written, and every handle the OS returns is released.

use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP, HDC,
};
use windows_sys::Win32::UI::Shell::ExtractIconExW;
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

/// Icons above this edge are not worth reading.
const MAX_EDGE: i32 = 512;

/// Straight (not premultiplied) RGBA pixels, top row first.
pub struct Bitmap {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

struct Icon(HICON);
impl Drop for Icon {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle came from ExtractIconExW and is destroyed exactly once.
            unsafe { DestroyIcon(self.0) };
        }
    }
}

struct Gdi(HBITMAP);
impl Drop for Gdi {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the bitmap came from GetIconInfo and is deleted exactly once.
            unsafe { DeleteObject(self.0) };
        }
    }
}

struct Dc(HDC);
impl Drop for Dc {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the DC came from CreateCompatibleDC and is deleted exactly once.
            unsafe { DeleteDC(self.0) };
        }
    }
}

/// The icon at `index` of `path` (negative: a resource id, as `ExtractIconEx` defines it), the
/// small (16 px) one when `size <= 16`, else the large (32 px) one. `None` when the file has no
/// such icon or cannot be read, and for paths that are not on a local drive, which are never opened.
pub fn extract(path: &str, index: i32, size: u32) -> Option<Bitmap> {
    if path.is_empty() || path.contains('\0') || !crate::real_system::safe_to_read(path) {
        return None;
    }
    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let (mut large, mut small): (HICON, HICON) = (null_mut(), null_mut());
    // SAFETY: `wide` is NUL-terminated and outlives the call; the out pointers are valid and one
    // icon of each size is requested.
    let n = unsafe { ExtractIconExW(wide.as_ptr(), index, &mut large, &mut small, 1) };
    // Both handles are destroyed on every path, whatever was returned.
    let (large, small) = (Icon(large), Icon(small));
    if n == 0 {
        return None;
    }
    let chosen = if size <= 16 && !small.0.is_null() {
        &small
    } else if !large.0.is_null() {
        &large
    } else {
        &small
    };
    bitmap_of(chosen.0)
}

fn bitmap_of(icon: HICON) -> Option<Bitmap> {
    if icon.is_null() {
        return None;
    }
    // SAFETY: ICONINFO is plain data; zero is a valid starting value.
    let mut info: ICONINFO = unsafe { zeroed() };
    // SAFETY: `icon` is a live icon handle and `info` a valid out pointer.
    if unsafe { GetIconInfo(icon, &mut info) } == 0 {
        return None;
    }
    let (color, mask) = (Gdi(info.hbmColor), Gdi(info.hbmMask));
    if color.0.is_null() {
        // Monochrome icons (colour bitmap absent) are not drawn.
        return None;
    }
    // SAFETY: BITMAP is plain data.
    let mut bm: BITMAP = unsafe { zeroed() };
    // SAFETY: `color.0` is a live bitmap and `bm` has the size passed.
    let got = unsafe {
        GetObjectW(
            color.0,
            size_of::<BITMAP>() as i32,
            (&mut bm as *mut BITMAP).cast(),
        )
    };
    if got == 0
        || bm.bmWidth <= 0
        || bm.bmHeight <= 0
        || bm.bmWidth > MAX_EDGE
        || bm.bmHeight > MAX_EDGE
    {
        return None;
    }
    // SAFETY: a null window gives a memory DC compatible with the screen.
    let dc = Dc(unsafe { CreateCompatibleDC(null_mut()) });
    if dc.0.is_null() {
        return None;
    }
    let (w, h) = (bm.bmWidth as usize, bm.bmHeight as usize);
    let mut rgba = read_bits(dc.0, color.0, w, h)?;
    // BGRA -> RGBA.
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    // Icons without an alpha channel carry transparency in the AND mask (black = opaque).
    if rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
        let m = if mask.0.is_null() {
            None
        } else {
            read_bits(dc.0, mask.0, w, h)
        };
        for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let opaque = m.as_ref().is_none_or(|m| m.get(i * 4) == Some(&0));
            px[3] = if opaque { 255 } else { 0 };
        }
    }
    Some(Bitmap {
        width: w,
        height: h,
        rgba,
    })
}

/// The bitmap as top-down 32-bit BGRA (a 1-bit mask converts to black/white).
fn read_bits(dc: HDC, bmp: HBITMAP, w: usize, h: usize) -> Option<Vec<u8>> {
    // SAFETY: BITMAPINFO is plain data.
    let mut bi: BITMAPINFO = unsafe { zeroed() };
    bi.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w as i32,
        biHeight: -(h as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: 0,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    let mut buf = vec![0u8; w * h * 4];
    // SAFETY: `buf` holds `h` rows of `w` 32-bit pixels, as `bi` describes; `bmp` is a live bitmap
    // not selected into another DC.
    let lines = unsafe {
        GetDIBits(
            dc,
            bmp,
            0,
            h as u32,
            buf.as_mut_ptr().cast(),
            &mut bi,
            DIB_RGB_COLORS,
        )
    };
    (lines != 0).then_some(buf)
}
