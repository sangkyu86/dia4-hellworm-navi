use dia4_overlay_lib::{compatibility as os, data_dir, resources, vision};
use std::{fs, io::Write, sync::OnceLock, time::SystemTime};

static PROBE: OnceLock<&'static str> = OnceLock::new();
static PATH: OnceLock<std::path::PathBuf> = OnceLock::new();

pub fn capture_status() -> &'static str {
    PROBE.get().copied().unwrap_or("대기")
}

pub fn record(line: &str) {
    if let Some(path) = PATH.get() {
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{line}");
        }
    }
}

pub fn begin(check_only: bool) {
    if let Some(dir) = data_dir() {
        let path = dir.join(if check_only {
            "windows-check.log"
        } else {
            "startup.log"
        });
        if fs::create_dir_all(&dir).is_ok() {
            if !check_only {
                let _ = fs::rename(&path, dir.join("startup.previous.log"));
            }
            if fs::File::create(&path).is_ok() {
                let _ = PATH.set(path);
            }
        }
    }
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(loc) = info.location() {
            record(&format!(
                "panic line={} column={}",
                loc.line(),
                loc.column()
            ));
        } else {
            record("panic");
        }
        prev(info);
    }));
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    record(&format!(
        "v{} UTC-unix={} Windows {}",
        env!("CARGO_PKG_VERSION"),
        now,
        os::version(os::build())
    ));
}

pub fn probe() {
    record(&format!(
        "compatibility={} light={} request_exclusion={}",
        os::manual(),
        resources::light(),
        os::use_exclusion()
    ));
    record("GDI capture");
    let status = match vision::capture_screen_roi(0, 0, 32, 32) {
        Ok(_) => "성공",
        Err(e) => {
            record(&format!("capture error {e}"));
            "실패"
        }
    };
    let _ = PROBE.set(status);
    record(&format!("capture={status}"));
}
