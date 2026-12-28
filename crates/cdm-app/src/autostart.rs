//! Autostart CDM saat login Windows (HKCU\...\Run).

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "CDM";

fn exe_cmdline() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    format!("\"{}\"", exe.display())
}

#[cfg(windows)]
mod imp {
    use super::{exe_cmdline, RUN_KEY, VALUE_NAME};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn open_key() -> Result<HKEY, String> {
        let sub = wide(RUN_KEY);
        let mut hkey: HKEY = std::ptr::null_mut();
        let err = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub.as_ptr(),
                0,
                std::ptr::null_mut(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if err != 0 {
            return Err(format!("RegCreateKeyExW gagal (kode {err})"));
        }
        Ok(hkey)
    }

    pub fn set_enabled(enabled: bool) -> Result<(), String> {
        let hkey = open_key()?;
        let name = wide(VALUE_NAME);
        let res = if enabled {
            let cmd = wide(&exe_cmdline());
            let bytes = (cmd.len() - 1) * 2;
            let err = unsafe {
                RegSetValueExW(
                    hkey,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    cmd.as_ptr() as *const u8,
                    bytes as u32,
                )
            };
            if err == 0 { Ok(()) } else { Err(format!("RegSetValueExW gagal (kode {err})")) }
        } else {
            let err = unsafe { RegDeleteValueW(hkey, name.as_ptr()) };
            // 2 = ERROR_FILE_NOT_FOUND: sudah tidak ada, anggap sukses.
            if err == 0 || err == 2 { Ok(()) } else { Err(format!("RegDeleteValueW gagal (kode {err})")) }
        };
        unsafe { RegCloseKey(hkey) };
        res
    }

    #[allow(dead_code)]
    pub fn is_enabled() -> bool {
        use windows_sys::Win32::System::Registry::{RegOpenKeyExW, RegQueryValueExW, KEY_QUERY_VALUE, REG_VALUE_TYPE};
        let sub = wide(RUN_KEY);
        let mut hkey: HKEY = std::ptr::null_mut();
        let err = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) };
        if err != 0 {
            return false;
        }
        let name = wide(VALUE_NAME);
        let mut ty: REG_VALUE_TYPE = 0;
        let mut size: u32 = 0;
        let err = unsafe {
            RegQueryValueExW(hkey, name.as_ptr(), std::ptr::null(), &mut ty, std::ptr::null_mut(), &mut size)
        };
        unsafe { RegCloseKey(hkey) };
        err == 0 && size > 0
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn set_enabled(_enabled: bool) -> Result<(), String> {
        Ok(())
    }
    #[allow(dead_code)]
    pub fn is_enabled() -> bool {
        false
    }
}

#[allow(unused_imports)]
pub use imp::{is_enabled, set_enabled};
