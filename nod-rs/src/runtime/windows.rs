use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg_attr(not(windows), allow(dead_code))]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn system_root() -> PathBuf {
    std::env::var_os("SYSTEMROOT")
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

pub fn system32() -> PathBuf {
    system_root().join("System32")
}

pub fn wsl_exe() -> PathBuf {
    system32().join("wsl.exe")
}

pub fn powershell_exe() -> PathBuf {
    system_root()
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

pub fn tar_exe() -> PathBuf {
    system32().join("tar.exe")
}

pub fn is_trusted_windows_binary(path: &Path) -> bool {
    let Ok(path) = path.canonicalize() else {
        return false;
    };
    let Ok(system) = system32().canonicalize() else {
        return false;
    };
    path.starts_with(system) && path.is_file()
}

pub fn hide_console(#[allow(unused_variables)] command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
}

#[cfg(windows)]
pub struct ProcessTree(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
unsafe impl Send for ProcessTree {}

#[cfg(windows)]
impl ProcessTree {
    pub fn around(child: &std::process::Child) -> std::io::Result<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let tree = Self(job);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let set = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if set == 0 || unsafe { AssignProcessToJobObject(job, child.as_raw_handle()) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(tree)
    }

    pub fn terminate(&self) {
        unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0, 1) };
    }
}

#[cfg(windows)]
impl Drop for ProcessTree {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

pub fn registered_distributions() -> Vec<(String, PathBuf)> {
    #[cfg(not(windows))]
    {
        Vec::new()
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::ERROR_SUCCESS;
        use windows_sys::Win32::System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW,
            RegGetValueW, RegOpenKeyExW,
        };
        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
        let root = wide(r"Software\Microsoft\Windows\CurrentVersion\Lxss");
        let mut key: HKEY = std::ptr::null_mut();
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, root.as_ptr(), 0, KEY_READ, &mut key) }
            != ERROR_SUCCESS
        {
            return Vec::new();
        }
        let read = |entry: &[u16], value: &str| {
            let value = wide(value);
            let mut buffer = [0u16; 1024];
            let mut size = std::mem::size_of_val(&buffer) as u32;
            let status = unsafe {
                RegGetValueW(
                    key,
                    entry.as_ptr(),
                    value.as_ptr(),
                    RRF_RT_REG_SZ,
                    std::ptr::null_mut(),
                    buffer.as_mut_ptr().cast(),
                    &mut size,
                )
            };
            let length = buffer.iter().position(|unit| *unit == 0).unwrap_or(0);
            (status == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buffer[..length]))
        };
        let mut found = Vec::new();
        for index in 0..256 {
            let mut entry = [0u16; 256];
            let mut length = entry.len() as u32;
            let status = unsafe {
                RegEnumKeyExW(
                    key,
                    index,
                    entry.as_mut_ptr(),
                    &mut length,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if status != ERROR_SUCCESS {
                break;
            }
            if let Some(name) = read(&entry, "DistributionName") {
                let disk = read(&entry, "BasePath").unwrap_or_default();
                found.push((name, PathBuf::from(disk)));
            }
        }
        unsafe { RegCloseKey(key) };
        found
    }
}

pub fn set_launch_at_login(enabled: bool) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Ok(())
    }
    #[cfg(windows)]
    {
        let exe = std::env::current_exe()
            .map_err(|e| format!("Could not resolve Nod executable: {e}"))?;
        let reg = system32().join("reg.exe");
        let mut command = Command::new(reg);
        if enabled {
            let value = format!("\"{}\"", exe.to_string_lossy());
            command.args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "Nod",
                "/t",
                "REG_SZ",
                "/d",
                &value,
                "/f",
            ]);
        } else {
            command.args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "Nod",
                "/f",
            ]);
        }
        hide_console(&mut command);
        let output = command
            .output()
            .map_err(|e| format!("Could not update startup setting: {e}"))?;
        if !enabled && !output.status.success() {
            return Ok(());
        }
        if output.status.success() {
            Ok(())
        } else {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(if err.is_empty() {
                "Windows could not update startup preference.".to_string()
            } else {
                err
            })
        }
    }
}

pub fn set_keep_awake(keep: bool) -> bool {
    #[cfg(not(windows))]
    {
        let _ = keep;
        false
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Power::{
            ES_CONTINUOUS, ES_SYSTEM_REQUIRED, GetSystemPowerStatus, SYSTEM_POWER_STATUS,
            SetThreadExecutionState,
        };
        let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        let known = unsafe { GetSystemPowerStatus(&mut status) } != 0;
        let plugged_in = !known || status.ACLineStatus != 0;
        let flags = if keep && plugged_in {
            ES_CONTINUOUS | ES_SYSTEM_REQUIRED
        } else {
            ES_CONTINUOUS
        };
        (unsafe { SetThreadExecutionState(flags) }) != 0
    }
}

pub fn confirm(title: &str, message: &str) -> bool {
    #[cfg(not(windows))]
    {
        let _ = (title, message);
        false
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_TOPMOST, MB_YESNO, MessageBoxW,
        };
        let wide =
            |value: &str| -> Vec<u16> { value.encode_utf16().chain(std::iter::once(0)).collect() };
        let title = wide(title);
        let message = wide(message);
        let answer = unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST,
            )
        };
        answer == IDYES
    }
}

pub fn open_url(url: &str) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Only web addresses can be opened outside Nod.".into());
    }
    open_external(url)
}

pub fn open_path(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err("That file is not available.".into());
    }
    open_external(&path.to_string_lossy())
}

pub fn open_text_file(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err("That file is not available.".into());
    }
    let mut command = Command::new("notepad.exe");
    command.arg(path);
    hide_console(&mut command);
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("The text editor could not open: {error}"))
}

#[cfg(windows)]
fn open_external(target: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(value: &str) -> Vec<u16> {
        std::ffi::OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    let operation = wide("open");
    let file = wide(target);
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize > 32 {
        Ok(())
    } else {
        Err("Windows could not open that item.".into())
    }
}

#[cfg(not(windows))]
fn open_external(_target: &str) -> Result<(), String> {
    Err("Opening external items is only available on Windows.".into())
}

pub fn pick_folder(title: &str, initial: Option<&Path>) -> Result<Option<PathBuf>, String> {
    #[cfg(not(windows))]
    {
        let _ = (title, initial);
        Err("Folder selection is only available on Windows.".into())
    }
    #[cfg(windows)]
    {
        let powershell = powershell_exe();
        if !powershell.is_file() {
            return Err("Nod could not find Windows PowerShell.".into());
        }
        let script = concat!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8;",
            "Add-Type -AssemblyName System.Windows.Forms;",
            "$d = New-Object System.Windows.Forms.FolderBrowserDialog;",
            "$d.Description = $env:NOD_DIALOG_TITLE;",
            "$d.UseDescriptionForTitle = $true;",
            "if ($env:NOD_DIALOG_INITIAL -and (Test-Path -LiteralPath $env:NOD_DIALOG_INITIAL)) { $d.SelectedPath = $env:NOD_DIALOG_INITIAL };",
            "if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { Write-Output $d.SelectedPath }"
        );
        let mut command = Command::new(powershell);
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ]);
        command.env("NOD_DIALOG_TITLE", title);
        if let Some(dir) = initial {
            command.env("NOD_DIALOG_INITIAL", dir);
        }
        hide_console(&mut command);
        let output = command
            .output()
            .map_err(|error| format!("Could not open folder picker: {error}"))?;
        if !output.status.success() {
            return Err("The folder picker did not complete cleanly.".into());
        }
        let selected = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if selected.is_empty() {
            Ok(None)
        } else {
            Ok(Some(PathBuf::from(selected)))
        }
    }
}

pub fn pick_runtime_archive(initial: Option<&Path>) -> Result<Option<PathBuf>, String> {
    #[cfg(not(windows))]
    {
        let _ = initial;
        Err("File selection is only available on Windows.".into())
    }
    #[cfg(windows)]
    {
        let powershell = powershell_exe();
        if !powershell.is_file() {
            return Err("Nod could not find Windows PowerShell.".into());
        }
        let script = concat!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8;",
            "Add-Type -AssemblyName System.Windows.Forms;",
            "$d = New-Object System.Windows.Forms.OpenFileDialog;",
            "$d.Title = 'Choose Nod Windows runtime file';",
            "$d.Filter = 'Nod runtime archives (*.tar.gz;*.tgz;*.tar)|*.tar.gz;*.tgz;*.tar|All files (*.*)|*.*';",
            "$d.CheckFileExists = $true;",
            "if ($env:NOD_DIALOG_INITIAL -and (Test-Path -LiteralPath $env:NOD_DIALOG_INITIAL)) { $d.InitialDirectory = $env:NOD_DIALOG_INITIAL };",
            "if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { Write-Output $d.FileName }"
        );
        let mut command = Command::new(powershell);
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ]);
        if let Some(dir) = initial {
            command.env("NOD_DIALOG_INITIAL", dir);
        }
        hide_console(&mut command);
        let output = command
            .output()
            .map_err(|error| format!("Could not open runtime archive picker: {error}"))?;
        if !output.status.success() {
            return Err("The file picker did not complete cleanly.".into());
        }
        let selected = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if selected.is_empty() {
            Ok(None)
        } else {
            Ok(Some(PathBuf::from(selected)))
        }
    }
}

pub fn protect_profile_directory(paths: &[&Path]) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let _ = paths;
        Ok(())
    }
    #[cfg(windows)]
    {
        let user = current_user_sid()?;
        let icacls = system32().join("icacls.exe");
        for path in paths {
            std::fs::create_dir_all(path)
                .map_err(|error| format!("Could not create {}: {error}", path.display()))?;
            let mut command = Command::new(&icacls);
            command.arg(path).args([
                "/inheritance:r",
                "/grant:r",
                &format!("*{user}:(OI)(CI)F"),
                "*S-1-5-18:(OI)(CI)F",
            ]);
            hide_console(&mut command);
            let output = command.output().map_err(|error| {
                format!("Could not protect runtime storage permissions: {error}")
            })?;
            if !output.status.success() {
                let detail = [&output.stderr, &output.stdout]
                    .map(|bytes| String::from_utf8_lossy(bytes).trim().to_string())
                    .into_iter()
                    .find(|text| !text.is_empty())
                    .unwrap_or_else(|| output.status.to_string());
                return Err(format!(
                    "Windows could not protect the private runtime folder permissions: {detail}"
                ));
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
fn current_user_sid() -> Result<String, String> {
    let mut command = Command::new(system32().join("whoami.exe"));
    command.args(["/user", "/fo", "csv", "/nh"]);
    hide_console(&mut command);
    let output = command
        .output()
        .map_err(|error| format!("Could not read the Windows user ID: {error}"))?;
    parse_user_sid(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| {
        format!(
            "Could not read the Windows user ID: whoami.exe returned no user ID ({}).",
            output.status
        )
    })
}

#[cfg(any(windows, test))]
fn parse_user_sid(output: &str) -> Option<String> {
    let sid = output.trim().rsplit(',').next()?.trim().trim_matches('"');
    let valid = sid.strip_prefix("S-1-").is_some_and(|rest| {
        rest.split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    });
    valid.then(|| sid.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_user_id_is_granted_the_private_folders() {
        assert_eq!(
            parse_user_sid("\"pc\\a, b\",\"S-1-5-21-1-2-3-1001\"\r\n").as_deref(),
            Some("S-1-5-21-1-2-3-1001")
        );
        for bad in [
            "",
            "\"pc\\user\"",
            "\"a\",\"S-1-5-21-1 /grant\"",
            "\"a\",\"S-1-\"",
        ] {
            assert_eq!(parse_user_sid(bad), None, "{bad}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn private_folders_lose_inherited_access() {
        let icacls = |path: &Path, args: &[&str]| {
            let output = Command::new(system32().join("icacls.exe"))
                .arg(path)
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8_lossy(&output.stdout).to_string()
        };
        let parent = std::env::temp_dir().join(format!("nod-acl-{}", crate::util::uuid()));
        std::fs::create_dir_all(&parent).unwrap();
        icacls(&parent, &["/grant", "*S-1-1-0:(OI)(CI)R"]);
        let dir = parent.join("private");
        std::fs::create_dir_all(&dir).unwrap();
        let before = icacls(&dir, &[]);
        protect_profile_directory(&[&dir]).unwrap();
        let after = icacls(&dir, &[]);
        std::fs::remove_dir_all(&parent).unwrap();
        assert!(before.contains("(I)"), "{before}");
        assert!(!after.contains("(I)"), "{after}");
        assert!(!after.contains("(R)"), "{after}");
        assert!(after.matches(":(OI)(CI)(F)").count() >= 2, "{after}");
    }
}
