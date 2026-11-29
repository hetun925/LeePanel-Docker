fn main() {
    // 只有桌面版需要 tauri-build（生成 context / 权限 schema）。
    // Web/Docker 构建使用 --no-default-features --features web，跳过 Tauri。
    // Keep the reference inside cfg(feature = "desktop") so the Web build
    // script does not link the Tauri build dependency at all.
    #[cfg(feature = "desktop")]
    if std::env::var_os("CARGO_FEATURE_DESKTOP").is_some() {
        tauri_build::build()
    }
}
