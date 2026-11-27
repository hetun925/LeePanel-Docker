fn main() {
    // 只有桌面版需要 tauri-build（生成 context / 权限 schema）。
    // Web/Docker 构建使用 --no-default-features --features web，跳过 Tauri。
    if std::env::var_os("CARGO_FEATURE_DESKTOP").is_some() {
        tauri_build::build()
    }
}
