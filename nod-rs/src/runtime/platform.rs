#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Win32X64,
    LinuxX64,
    Other,
}

impl Platform {
    pub const fn current() -> Self {
        if cfg!(all(windows, target_arch = "x86_64")) {
            Self::Win32X64
        } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            Self::LinuxX64
        } else {
            Self::Other
        }
    }

    pub const fn js_name(self) -> &'static str {
        match self {
            Self::Win32X64 => "win32",
            Self::LinuxX64 => "linux",
            Self::Other => "other",
        }
    }

    pub const fn unsupported_reason(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Win32X64 => None,
            Self::LinuxX64 => Some((
                "This Linux desktop build connects to a Nod server. It does not start a private computer on this machine.",
                "Run Nod on the server with Docker, then connect this app to its address and token. The Windows app can also start a private computer locally.",
            )),
            Self::Other => Some((
                "This build connects to a Nod server, but it cannot start a local private computer.",
                "Run the Windows app on this computer to start the private computer locally, then connect this build to that server.",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Platform;

    #[test]
    fn platform_names_match_the_desktop_contract() {
        assert_eq!(Platform::Win32X64.js_name(), "win32");
        assert_eq!(Platform::LinuxX64.js_name(), "linux");
        assert_eq!(Platform::Other.js_name(), "other");
    }

    #[test]
    fn windows_starts_its_local_computer() {
        assert!(Platform::Win32X64.unsupported_reason().is_none());
    }

    #[test]
    fn linux_points_at_a_server_build() {
        let (message, detail) = Platform::LinuxX64.unsupported_reason().expect("linux gap");
        assert!(message.contains("server"));
        assert!(detail.contains("Docker"));
        assert!(detail.contains("server"));
        assert!(!message.contains("WSL"));
        assert!(!detail.contains("WSL"));
        assert!(!detail.to_ascii_lowercase().contains("lima"));
    }
}
