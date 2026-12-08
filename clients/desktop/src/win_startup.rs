//! Start Drop when this Windows account signs in.
//!
//! The Options menu toggles a per-user Run key. The installer does not write
//! that key. The value is the path of this Drop.exe, quoted when needed.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, MAX_PATH};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_CREATE_KEY_DISPOSITION, REG_OPTION_NON_VOLATILE, REG_SZ,
    REG_VALUE_TYPE,
};

const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE_NAME: PCWSTR = w!("Drop");

/// Whether this account's Run key launches Drop.
pub fn enabled() -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_READ, &mut key) != ERROR_SUCCESS {
            return false;
        }
        let mut kind = REG_VALUE_TYPE::default();
        let mut size = 0u32;
        let status = RegQueryValueExW(key, VALUE_NAME, None, Some(&mut kind), None, Some(&mut size));
        let _ = RegCloseKey(key);
        status == ERROR_SUCCESS && size > 2
    }
}

/// Flip Start at login. Returns the new state.
pub fn toggle() -> bool {
    let on = !enabled();
    let _ = set(on);
    on
}

fn set(on: bool) -> Result<(), String> {
    if on {
        write_run_value()
    } else {
        delete_run_value()
    }
}

fn write_run_value() -> Result<(), String> {
    let command = launch_command()?;
    let wide: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
    unsafe {
        let mut key = HKEY::default();
        let mut disposition = REG_CREATE_KEY_DISPOSITION::default();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            Some(&mut disposition),
        );
        if status != ERROR_SUCCESS {
            return Err(format!("Couldn't open the Run key ({})", status.0));
        }
        let status = RegSetValueExW(key, VALUE_NAME, 0, REG_SZ, Some(bytes));
        let _ = RegCloseKey(key);
        if status != ERROR_SUCCESS {
            return Err(format!("Couldn't set Start at login ({})", status.0));
        }
        Ok(())
    }
}

fn delete_run_value() -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_SET_VALUE, &mut key) != ERROR_SUCCESS {
            return Ok(());
        }
        // Missing value is fine: Start at login is already off.
        let _ = RegDeleteValueW(key, VALUE_NAME);
        let _ = RegCloseKey(key);
        Ok(())
    }
}

fn launch_command() -> Result<String, String> {
    Ok(quote_command(&exe_path()?))
}

fn exe_path() -> Result<String, String> {
    unsafe {
        let mut buf = [0u16; MAX_PATH as usize];
        let len = GetModuleFileNameW(None, &mut buf);
        if len == 0 || len as usize >= buf.len() {
            return Err("Couldn't find Drop.exe.".into());
        }
        Ok(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn quote_command(path: &str) -> String {
    if path.contains([' ', '\t']) {
        format!("\"{path}\"")
    } else {
        path.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::quote_command;

    #[test]
    fn paths_with_spaces_are_quoted() {
        assert_eq!(quote_command(r"C:\Drop\Drop.exe"), r"C:\Drop\Drop.exe");
        assert_eq!(
            quote_command(r"C:\Program Files\Drop\Drop.exe"),
            r#""C:\Program Files\Drop\Drop.exe""#
        );
    }
}
