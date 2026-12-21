use std::sync::OnceLock;
use windows_sys::{
    Wdk::System::SystemServices::RtlGetVersion, Win32::System::SystemInformation::OSVERSIONINFOW,
};

pub fn build() -> u32 {
    static BUILD: OnceLock<u32> = OnceLock::new();
    *BUILD.get_or_init(|| unsafe {
        let mut os: OSVERSIONINFOW = std::mem::zeroed();
        os.dwOSVersionInfoSize = std::mem::size_of_val(&os) as u32;
        if RtlGetVersion(&mut os) == 0 {
            os.dwBuildNumber
        } else {
            0
        }
    })
}

pub fn version(n: u32) -> String {
    let name = match n {
        0 => return "버전 확인 실패".into(),
        10240 => "10 1507",
        10586 => "10 1511",
        14393 => "10 1607",
        15063 => "10 1703",
        16299 => "10 1709",
        17134 => "10 1803",
        17763 => "10 1809",
        18362 => "10 1903",
        18363 => "10 1909",
        19041 => "10 2004",
        19042 => "10 20H2",
        19043 => "10 21H1",
        19044 => "10 21H2",
        19045 => "10 22H2",
        22000 => "11 21H2",
        22621 => "11 22H2",
        22631 => "11 23H2",
        26100 => "11 24H2",
        26200 => "11 25H2",
        22000.. => "11",
        10240.. => "10",
        _ => "구버전",
    };
    format!("{name} x64 (빌드 {n})")
}

static MANUAL: OnceLock<bool> = OnceLock::new();
pub fn initialize(requested: bool) {
    MANUAL.get_or_init(|| requested);
}
pub fn manual() -> bool {
    MANUAL.get().copied().unwrap_or(false)
}

fn allows_exclusion(n: u32, manual: bool) -> bool {
    // On earlier builds 0x11 means WDA_MONITOR and obscures the terrain.
    n >= 19041 && !manual
}
pub fn use_exclusion() -> bool {
    allows_exclusion(build(), manual())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_policy_and_build_labels() {
        for n in [0, 14393, 17763, 18363, 19040] {
            assert!(!allows_exclusion(n, false));
        }
        for n in [19041, 19045, 22000, 26300] {
            assert!(allows_exclusion(n, false));
            assert!(!allows_exclusion(n, true));
        }
        assert_eq!(version(19045), "10 22H2 x64 (빌드 19045)");
        assert_eq!(version(26300), "11 x64 (빌드 26300)");
        assert!(version(19041).contains("2004"));
    }
}
