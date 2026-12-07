//! swaync — swaync notification-daemon IPC client for SigmaOS.
//!
//! Usage:
//!   swaync <event> [data-json]     Send a raw control event
//!   swaync config                  get_config
//!   swaync running                 get_running (list notifications)
//!   swaync reload                  reload_config
//!   swaync close <id>              close notification <id>
//!   swaync close-all               close_all
//!   swaync show '<json>'           show a notification (JSON data)
//!   swaync css '<json>'            set inline CSS
//!
//! Socket: $SWAYNC_SOCKET, else the sole $XDG_RUNTIME_DIR/swaync-*/
//! swaync-control.sock.

use sigmaos_swaync::ipc;
use std::process::ExitCode;

fn usage() -> ! {
    eprintln!("usage: swaync <event> [data-json] | config | running | reload | close <id> | close-all | show <json> | css <json>");
    std::process::exit(2);
}

fn send(event: &str, data: Option<&str>) -> ExitCode {
    match ipc::event(event, data) {
        Ok(reply) => {
            println!("{reply}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("swaync: {e}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else { usage() };

    match cmd.as_str() {
        "config" => send("get_config", None),
        "running" => send("get_running", None),
        "reload" => send("reload_config", None),
        "close" => {
            let Some(id) = args.get(1) else { usage() };
            let data = format!("{{\"id\":{id}}}");
            send("close", Some(&data))
        }
        "close-all" => send("close_all", None),
        "show" => {
            let Some(json) = args.get(1) else { usage() };
            send("show", Some(json))
        }
        "css" => {
            let Some(json) = args.get(1) else { usage() };
            send("set_css", Some(json))
        }
        _ => {
            // Raw event passthrough: swaync <event> [data-json]
            let data = args.get(1).map(String::as_str);
            send(cmd, data)
        }
    }
}
