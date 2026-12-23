// Tanpa jendela konsol pada build rilis Windows.
#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

#![recursion_limit = "256"]

mod agent;
mod caps;
mod detect;
mod sdcpp;
mod box_api;
mod repos;
mod wslbox;
mod apimodels;
mod apps;
mod catalog;
mod connectors;
mod safety_api;
mod chatstream;
mod computer;
mod config;
mod cursor_mcp;
mod engine;
mod instant;
mod mcp;
mod mediaplan;
mod models;
mod permissions;
mod registry;
mod distill;
mod journal;
mod resources;
mod taskpark;
mod safety;
mod runs;
mod sandbox;
mod skills;
mod store;
mod office;
mod tools;
mod error;
mod fsbrowse;
mod graphify;
mod hf;
mod home;
mod jobs;
mod comfy;
mod lan;
mod lan_box;
mod lan_mcp;
mod lan_model;
mod lan_net;
mod ollama;
mod pets;
mod provision;
mod pyportable;
mod runtimes;
mod server;
mod storage;
mod storage_move;
mod tidy;
mod updater;
mod upgrade;
mod usage;
mod vault;
mod window;
mod f5;
mod rangefile;
mod voice;
mod whisper;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Server MCP Cursor bawaan: stdout = protokol JSON-RPC, jadi ditangani SEBELUM server/jendela/banner apa pun.
    if args.iter().any(|a| a == "--mcp-cursor") {
        cursor_mcp::run_stdio();
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("NeVa Agents {}", server::VERSION);
        return;
    }
    let headless = args.iter().any(|a| a == "--server" || a == "--no-window");
    let open_browser = args.iter().any(|a| a == "--open");

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tidak bisa memulai runtime");
    let running = match rt.block_on(server::start()) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("NeVa gagal memulai server: {e}");
            std::process::exit(1);
        }
    };

    println!("\n  NeVa Agents {}\n  Buka : {}\n", server::VERSION, running.url);

    if open_browser {
        let _ = open::that(&running.url);
    }
    let app = running.app.clone();
    if headless || open_browser {
        // Mode server saja (tanpa jendela): berhenti dengan Ctrl+C.
        rt.block_on(async {
            let _ = tokio::signal::ctrl_c().await;
            server::shutdown(&app).await;
        });
        return;
    }
    // `window::run` tidak pernah kembali; runtime tetap hidup selama jendela terbuka.
    let handle = rt.handle().clone();
    window::run(running.url.clone(), running.port, move || {
        handle.block_on(server::shutdown(&app));
    });
}
