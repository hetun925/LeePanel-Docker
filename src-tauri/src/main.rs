// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(feature = "desktop")]
    app_lib::run();

    // Web 版本不使用这个二进制（见 src/bin/leepanel-server.rs）。
    #[cfg(not(feature = "desktop"))]
    {
        eprintln!("This binary is the desktop entry point. Build the web server with --bin leepanel-server --no-default-features --features web");
        std::process::exit(2);
    }
}
