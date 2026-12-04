// Pas de console noire en version finale.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod engine;
mod server;

use std::sync::Arc;

fn main() {
    let app = Arc::new(server::App::new());
    server::cleanup_old(&app);
    server::install_crash_report(app.clone());

    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("runtime");
    let port = rt.block_on(server::start(app.clone()));
    let url = format!("http://127.0.0.1:{}/", port);

    if std::env::args().any(|a| a == "--no-window") {
        println!("L1 Weapon Studio : {}", url);
        rt.block_on(std::future::pending::<()>());
        return;
    }

    let app2 = app.clone();
    let tauri_app = tauri::Builder::default()
        .setup(move |a| {
            tauri::WebviewWindowBuilder::new(a, "main", tauri::WebviewUrl::External(url.parse().expect("url")))
                .title("L1 Weapon Studio")
                .inner_size(1400.0, 880.0)
                .min_inner_size(1000.0, 640.0)
                .center()
                .build()?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("impossible de démarrer L1 Weapon Studio");

    tauri_app.run(move |h, ev| match ev {
        // fenêtre fermée pendant un envoi Discord : on finit l'envoi en arrière-plan avant de quitter
        tauri::RunEvent::ExitRequested { code: None, api, .. } if server::discord_pending() => {
            api.prevent_exit();
            let h = h.clone();
            std::thread::spawn(move || {
                let t0 = std::time::Instant::now();
                while server::discord_pending() && t0.elapsed() < std::time::Duration::from_secs(900) {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                h.exit(0);
            });
        }
        tauri::RunEvent::Exit => {
            server::stop_now_playing(&app2);
            let _ = std::fs::remove_dir_all(&app2.paths.tmp);
        }
        _ => {}
    });
    drop(rt);
}
