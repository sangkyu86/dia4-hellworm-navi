//! Session-wide budget. Entering the light profile is sticky so changing
//! memory pressure never causes repeated WebView or compute device creation.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    OnceLock,
};

static PRESSURE: AtomicBool = AtomicBool::new(false);
const MIB: u64 = 1024 * 1024;

fn constrained(total: u64, available: u64, commit: u64) -> bool {
    total <= 8192 * MIB || available < 1536 * MIB || commit < 1024 * MIB
}

#[cfg(windows)]
pub fn check_memory() {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of_val(&m) as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } != 0
        && constrained(m.ullTotalPhys, m.ullAvailPhys, m.ullAvailPageFile)
    {
        reduce_load();
    }
}

#[cfg(not(windows))]
pub fn check_memory() {}

pub(crate) fn reduce_load() {
    PRESSURE.store(true, Ordering::Relaxed);
}

pub fn light() -> bool {
    static LOW: OnceLock<bool> = OnceLock::new();
    *LOW.get_or_init(|| {
        #[cfg(windows)]
        if crate::compatibility::manual() {
            return true;
        }
        check_memory();
        let old_cpu = {
            #[cfg(target_arch = "x86_64")]
            {
                !std::is_x86_feature_detected!("avx2")
            }
            #[cfg(not(target_arch = "x86_64"))]
            {
                false
            }
        };
        old_cpu
            || std::thread::available_parallelism().is_ok_and(|n| n.get() <= 4)
            || std::env::var_os("DIA4_LOW_MEMORY").as_deref() == Some(std::ffi::OsStr::new("1"))
    }) || PRESSURE.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn low_ram_or_low_commit_uses_light_profile() {
        assert!(constrained(8192 * MIB, 4000 * MIB, 6000 * MIB));
        assert!(constrained(16384 * MIB, 900 * MIB, 3000 * MIB));
        assert!(constrained(32768 * MIB, 6000 * MIB, 700 * MIB));
        assert!(!constrained(16384 * MIB, 5000 * MIB, 5000 * MIB));
    }
}
