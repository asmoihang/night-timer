// Use the Windows resource API so that packaging also works with the self-contained GNU toolchain.
use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path};
#[link(name = "kernel32")]
extern "system" {
    fn BeginUpdateResourceW(path: *const u16, clear: i32) -> *mut c_void;
    fn UpdateResourceW(
        h: *mut c_void,
        kind: *const u16,
        id: *const u16,
        lang: u16,
        buf: *const u8,
        n: u32,
    ) -> i32;
    fn EndUpdateResourceW(h: *mut c_void, discard: i32) -> i32;
}
fn main() {
    let input = Path::new("target/release/night-timer.exe");
    let output = Path::new("target/release/定时关机.exe");
    std::fs::copy(input, output).unwrap();
    let file: Vec<u16> = output.as_os_str().encode_wide().chain([0]).collect();
    let ico = include_bytes!("assets/moon.ico");
    unsafe {
        let h = BeginUpdateResourceW(file.as_ptr(), 0);
        assert!(!h.is_null(), "{}", std::io::Error::last_os_error());
        let add = |ty: usize, id: usize, b: &[u8]| {
            assert_ne!(
                UpdateResourceW(
                    h,
                    ty as *const u16,
                    id as *const u16,
                    0,
                    b.as_ptr(),
                    b.len() as u32
                ),
                0,
                "{}",
                std::io::Error::last_os_error()
            );
        };
        let n = u16::from_le_bytes(ico[4..6].try_into().unwrap());
        let mut group = ico[..6].to_vec();
        for i in 0..n {
            let off = 6 + i as usize * 16;
            let len = u32::from_le_bytes(ico[off + 8..off + 12].try_into().unwrap()) as usize;
            let pos = u32::from_le_bytes(ico[off + 12..off + 16].try_into().unwrap()) as usize;
            add(3, i as usize + 1, &ico[pos..pos + len]);
            group.extend(&ico[off..off + 12]);
            group.extend((i + 1).to_le_bytes());
        }
        add(14, 1, &group);
        add(24, 1, include_bytes!("app.manifest"));
        // Keep the license notices inside the portable application.
        add(10, 101, include_bytes!("LICENSE"));
        add(10, 102, include_bytes!("THIRD_PARTY_NOTICES.txt"));
        assert_ne!(
            EndUpdateResourceW(h, 0),
            0,
            "{}",
            std::io::Error::last_os_error()
        );
    }
    println!("{}", output.display());
}
