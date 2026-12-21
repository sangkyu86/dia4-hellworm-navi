pub mod automatch;
#[cfg(windows)]
pub mod compatibility;
pub mod ocr;
pub mod overlay;
pub mod resources;
pub mod vision;
pub mod worker;

pub fn data_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|p| std::path::PathBuf::from(p).join("com.dia4tools.hellworm"))
}
