pub use snapsub_core::profiles::*;

pub fn profiles_path(paths: &crate::config::AppPaths) -> std::path::PathBuf {
    paths.home.join("config").join("translation-profiles.json")
}
