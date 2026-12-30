use crate::schedule::Now;
use crate::ui::{Art, Model};
use std::collections::BTreeMap;
use std::mem::{size_of, zeroed};
use std::ptr::{copy_nonoverlapping, null_mut};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*};

// Draw the same frame for WM_PAINT and the offscreen rendering tests. The bitmap is
// top-down BGRA. Chinese labels use Windows' fallback fonts, not a bundled web font.
pub unsafe fn render(art: &mut Art, m: &Model, n: Now, w: i32, h: i32) -> Option<Vec<u8>> {
    if w <= 0 || h <= 0 || w > 4096 || h > 4096 {
        return None;
    }
    let factor = if w < 760 { 2 } else { 1 };
    let (pw, ph) = (w * factor, h * factor);
    let mut f = art.render(m, n, pw as u32, ph as u32);
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        return None;
    }
    let info = bitmap(pw, ph);
    let mut ptr = null_mut();
    let dib = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
    if dib.is_null() {
        DeleteDC(dc);
        return None;
    }
    let old = SelectObject(dc, dib);
    let data = f.pix.data_mut();
    for p in data.chunks_exact_mut(4) {
        p.swap(0, 2)
    }
    copy_nonoverlapping(data.as_ptr(), ptr as *mut u8, data.len());
    SetBkMode(dc, TRANSPARENT as i32);
    let mut fonts = BTreeMap::new();
    for t in f.labels {
        let px = (t.size * f.scale).round() as i32;
        let font = *fonts.entry((px, t.weight, t.latin)).or_insert_with(|| {
            let family = if t.latin {
                windows_sys::w!("Segoe UI")
            } else {
                windows_sys::w!("Microsoft YaHei")
            };
            CreateFontW(
                -px,
                0,
                0,
                0,
                t.weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                ANTIALIASED_QUALITY as u32,
                DEFAULT_PITCH as u32,
                family,
            )
        });
        let original = SelectObject(dc, font);
        let x = (t.x * f.scale).round() as i32;
        let y = ((t.y - if t.latin { t.size * 0.011 } else { 0. }) * f.scale).round() as i32;
        let mut pos = RECT {
            left: x - pw,
            top: y - px,
            right: x + pw,
            bottom: y + px,
        };
        SetTextColor(dc, t.color.swap_bytes() >> 8);
        let s = t.s.encode_utf16().collect::<Vec<_>>();
        DrawTextW(
            dc,
            s.as_ptr(),
            s.len() as i32,
            &mut pos,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_NOCLIP,
        );
        SelectObject(dc, original);
    }
    GdiFlush();
    for (_, font) in fonts {
        DeleteObject(font);
    }
    let src = std::slice::from_raw_parts(ptr as *const u8, data.len());
    let mut out = vec![255u8; (4 * w * h) as usize];
    if factor == 1 {
        out.copy_from_slice(src)
    } else {
        let stride = pw as usize * 4;
        for (y, row) in out.chunks_exact_mut(w as usize * 4).enumerate() {
            let rows = &src[2 * y * stride..][..stride * 2];
            for (p, x) in row.chunks_exact_mut(4).zip((0..stride).step_by(8)) {
                for i in 0..3 {
                    p[i] = ((rows[x + i] as u16
                        + rows[x + 4 + i] as u16
                        + rows[x + stride + i] as u16
                        + rows[x + stride + 4 + i] as u16
                        + 2)
                        / 4) as u8;
                }
            }
        }
    }
    SelectObject(dc, old);
    DeleteObject(dib);
    DeleteDC(dc);
    Some(out)
}

unsafe fn bitmap(w: i32, h: i32) -> BITMAPINFO {
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    info
}

pub unsafe fn blit(dc: HDC, w: i32, h: i32, data: &[u8]) {
    if w <= 0 || h <= 0 || data.len() != (w * h * 4) as usize {
        return;
    }
    SetDIBitsToDevice(
        dc,
        0,
        0,
        w as u32,
        h as u32,
        0,
        0,
        0,
        h as u32,
        data.as_ptr().cast(),
        &bitmap(w, h),
        DIB_RGB_COLORS,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Local, TimeZone};
    #[test]
    fn render_views() {
        let mut art = Art::new();
        let n = Now {
            wall: Local
                .with_ymd_and_hms(2026, 12, 30, 22, 30, 0)
                .unwrap()
                .timestamp_millis(),
            ticks: 1000,
        };
        let mut m = Model::new(n);
        for (name, t) in [
            ("start", 0),
            ("fixed", 0),
            ("run", 1062),
            ("alert", 3555),
            ("locked", 0),
            ("locked-run", 1062),
            ("locked-alert", 3555),
        ] {
            m.plan = None;
            m.form.force_when_locked = name.starts_with("locked");
            m.form.fixed = name == "fixed";
            if m.form.fixed {
                m.form.put(true, 0);
                m.form.put(false, 15);
            }
            if t > 0 {
                m.plan = m.form.plan(n).ok()
            }
            let now = Now {
                wall: n.wall + t * 1000,
                ticks: n.ticks + t * 1000,
            };
            if let Some(ref mut p) = m.plan {
                p.poll(now);
            }
            for (w, h) in [
                (408, m.height()),
                (612, m.height() * 3 / 2),
                (816, m.height() * 2),
            ] {
                let mut px = unsafe { render(&mut art, &m, now, w, h) }.unwrap();
                assert_eq!(px.len(), (w * h * 4) as usize);
                if let Some(dir) = std::env::var_os("TIMER_SNAPSHOTS") {
                    for c in px.chunks_exact_mut(4) {
                        c.swap(0, 2);
                        c[3] = 255
                    }
                    let snap = tiny_skia::Pixmap::from_vec(
                        px,
                        tiny_skia::IntSize::from_wh(w as u32, h as u32).unwrap(),
                    )
                    .unwrap();
                    snap.save_png(std::path::Path::new(&dir).join(format!("{name}-{w}.png")))
                        .unwrap()
                }
            }
        }
    }
}
