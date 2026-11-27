//! Headless LeePanel web server entry point (Docker/NAS).
//!
//! Build:
//!   cargo build --release --bin leepanel-server --no-default-features --features web

fn healthcheck() -> i32 {
    use std::io::{Read, Write};

    let port = std::env::var("LEEPANEL_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .or_else(|| {
            std::env::var("LEEPANEL_BIND").ok().and_then(|bind| {
                bind.rsplit(':')
                    .next()
                    .and_then(|value| value.parse::<u16>().ok())
            })
        })
        .unwrap_or(8080);
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream =
        match std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(3)) {
            Ok(stream) => stream,
            Err(e) => {
                eprintln!("healthcheck failed: connect {}: {}", addr, e);
                return 1;
            }
        };
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(3)));

    let request = format!(
        "GET /healthz HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nUser-Agent: leepanel-healthcheck\r\n\r\n",
        port
    );
    if let Err(e) = stream.write_all(request.as_bytes()) {
        eprintln!("healthcheck failed: write: {}", e);
        return 1;
    }
    let mut response = String::new();
    if let Err(e) = stream.read_to_string(&mut response) {
        eprintln!("healthcheck failed: read: {}", e);
        return 1;
    }
    let status_ok = response
        .lines()
        .next()
        .map(|line| {
            let mut parts = line.split_whitespace();
            parts.next().is_some_and(|version| version.starts_with("HTTP/"))
                && parts.next() == Some("200")
        })
        .unwrap_or(false);
    if status_ok {
        0
    } else {
        eprintln!(
            "healthcheck failed: unexpected response: {}",
            response.lines().next().unwrap_or("<empty>")
        );
        1
    }
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    if arg == "healthcheck" {
        std::process::exit(healthcheck());
    }

    #[cfg(feature = "web")]
    {
        if let Err(e) = app_lib::web::run() {
            eprintln!("leepanel-server: fatal: {}", e);
            std::process::exit(1);
        }
    }
    #[cfg(not(feature = "web"))]
    {
        eprintln!("leepanel-server requires --features web");
        std::process::exit(2);
    }
}
