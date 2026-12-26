/// Sisa ruang disk (bytes) untuk path yang diberikan.
pub fn free_bytes(path: &str) -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut available: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut available,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok != 0 {
            Some(available)
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// Dialog pilih folder native Windows. `None` bila user membatalkan.
pub fn pick_folder(title: &str, start: Option<&str>) -> Option<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{
            SHBrowseForFolderW, SHGetPathFromIDListW, BROWSEINFOW, BIF_NEWDIALOGSTYLE,
            BIF_RETURNONLYFSDIRS,
        };

        let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let mut display = vec![0u16; 260];
        let start_w: Vec<u16> = start
            .unwrap_or("")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        let mut bi: BROWSEINFOW = unsafe { std::mem::zeroed() };
        bi.hwndOwner = std::ptr::null_mut();
        bi.pidlRoot = std::ptr::null_mut();
        bi.pszDisplayName = display.as_mut_ptr();
        bi.lpszTitle = title_w.as_ptr();
        bi.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
        let _ = start_w;

        unsafe {
            let pidl = SHBrowseForFolderW(&bi);
            if pidl.is_null() {
                return None;
            }
            let mut path_buf = vec![0u16; 260];
            let ok = SHGetPathFromIDListW(pidl, path_buf.as_mut_ptr());
            CoTaskMemFree(pidl as *const core::ffi::c_void);
            if ok == 0 {
                return None;
            }
            let end = path_buf.iter().position(|c| *c == 0).unwrap_or(0);
            Some(String::from_utf16_lossy(&path_buf[..end]))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (title, start);
        None
    }
}
