pub mod commands;
pub mod database;
pub mod models;
pub mod services;
pub mod utils;

use crate::commands::AppState;
use crate::database::Database;
use crate::services::cover_storage::{cache_existing_remote_covers, resolve_local_cover_path};
use crate::services::monitoring::MonitoringService;
use crate::services::page_cache::{read_cached_page, write_cached_page};
use crate::services::safe_http::{safe_fetch, SafeFetchOptions};
use crate::services::security::{SecurityService, BLOCKED_AD_DOMAINS};
use crate::services::sources::SourceRegistry;
use crate::services::sync::SyncService;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(desktop)]
use tauri::menu::{Menu, MenuItem};
#[cfg(desktop)]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{http::Response, Manager};
use url::Url;

fn text_response(status: u16, body: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header("Content-Type", "text/plain; charset=utf-8")
        .header("X-Content-Type-Options", "nosniff")
        .body(body.as_bytes().to_vec())
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

#[cfg(desktop)]
fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "show", "Abrir MangaX", true, None::<&str>)?;
    let check_item = MenuItem::with_id(
        app,
        "check_now",
        "Verificar Atualizações Agora",
        true,
        None::<&str>,
    )?;
    let quit_item = MenuItem::with_id(app, "quit", "Sair", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &check_item, &quit_item])?;

    let mut builder = TrayIconBuilder::with_id("mangax-tray")
        .menu(&menu)
        .tooltip("MangaX — Rastreador & Leitor de Mangás")
        .on_menu_event(|app_handle, event| match event.id.as_ref() {
            "show" => {
                if let Some(window) = app_handle.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            }
            "check_now" => {
                let handle = app_handle.clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<AppState>();
                    let _ = state
                        .monitoring
                        .run_verification_cycle(None, Some(&handle))
                        .await;
                });
            }
            "quit" => {
                app_handle.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app_handle = tray.app_handle();
                if let Some(window) = app_handle.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    let _ = builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .register_asynchronous_uri_scheme_protocol("mangax", |ctx, request, responder| {
            let app_handle = ctx.app_handle().clone();
            let uri_string = request.uri().to_string();

            tauri::async_runtime::spawn(async move {
                let state = app_handle.state::<AppState>();
                let Ok(parsed_uri) = Url::parse(&uri_string) else {
                    responder.respond(text_response(400, "Invalid mangax URI"));
                    return;
                };

                let path = parsed_uri.path();

                // 1. Local resized cover images: mangax://localhost/covers/{filename}
                if let Some(filename) = path.strip_prefix("/covers/") {
                    let covers_dir = state.db.covers_dir();
                    let Some(file_path) = resolve_local_cover_path(&covers_dir, filename) else {
                        responder.respond(text_response(400, "Invalid cover filename"));
                        return;
                    };
                    match tokio::fs::read(&file_path).await {
                        Ok(bytes) => {
                            let resp = Response::builder()
                                .status(200)
                                .header("Content-Type", "image/webp")
                                .header("Cache-Control", "public, max-age=31536000, immutable")
                                .header("X-Content-Type-Options", "nosniff")
                                .body(bytes)
                                .unwrap_or_else(|_| text_response(500, "Failed to build cover response"));
                            responder.respond(resp);
                        }
                        Err(_) => {
                            responder.respond(text_response(404, "Cover not found"));
                        }
                    }
                    return;
                }

                // 2. Ad-protected reader image proxy: mangax://localhost/proxy?url=...
                if path == "/proxy" {
                    let image_url = parsed_uri
                        .query_pairs()
                        .find(|(k, _)| k == "url")
                        .map(|(_, v)| v.into_owned())
                        .unwrap_or_default();

                    if image_url.is_empty() {
                        responder.respond(text_response(400, "Missing url parameter"));
                        return;
                    }

                    let check = state.security.is_url_allowed(&image_url);
                    if !check.allowed {
                        let reason = check.reason.unwrap_or_else(|| "Disallowed URL".to_string());
                        responder.respond(text_response(
                            403,
                            &format!("URL blocked by MangaX Ad-Protection: {reason}"),
                        ));
                        return;
                    }

                    let page_cache_dir = state.db.page_cache_dir();
                    if let Some(cached) = {
                        let dir = page_cache_dir.clone();
                        let key_url = image_url.clone();
                        tokio::task::spawn_blocking(move || read_cached_page(&dir, &key_url))
                            .await
                            .ok()
                            .flatten()
                    } {
                        let resp = Response::builder()
                            .status(200)
                            .header("Content-Type", cached.content_type)
                            .header("Cache-Control", "public, max-age=86400")
                            .header("X-Content-Type-Options", "nosniff")
                            .body(cached.bytes)
                            .unwrap_or_else(|_| text_response(500, "Failed to build cached image response"));
                        responder.respond(resp);
                        return;
                    }

                    let Ok(parsed_target) = Url::parse(&image_url) else {
                        responder.respond(text_response(400, "Invalid target URL"));
                        return;
                    };
                    let target_host = parsed_target
                        .host_str()
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let referer = if target_host == "demoniclibs.com"
                        || target_host.ends_with(".demoniclibs.com")
                        || target_host == "librarydm.com"
                        || target_host.ends_with(".librarydm.com")
                    {
                        "https://demonicscans.org/".to_string()
                    } else {
                        parsed_target.origin().ascii_serialization()
                    };

                    let mut candidate_urls = vec![image_url.clone()];
                    if target_host == "demoniclibs.com" || target_host.ends_with(".demoniclibs.com") {
                        let mirror = image_url.replacen("demoniclibs.com", "librarydm.com", 1);
                        if mirror != image_url {
                            candidate_urls.push(mirror);
                        }
                    }

                    let mut last_error: Option<(u16, String)> = None;
                    for attempt_url in candidate_urls {
                        let check_attempt = state.security.is_url_allowed(&attempt_url);
                        if !check_attempt.allowed {
                            continue;
                        }
                        match safe_fetch(
                            &attempt_url,
                            SafeFetchOptions {
                                allowed_domains: None,
                                allow_subdomains: true,
                                blocked_domains: BLOCKED_AD_DOMAINS
                                    .iter()
                                    .map(|s| s.to_string())
                                    .collect(),
                                timeout_ms: 15_000,
                                max_bytes: 20 * 1024 * 1024,
                                headers: vec![
                                    (
                                        "User-Agent".into(),
                                        "Mozilla/5.0 (Linux; Android 14; Mobile) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Mobile Safari/537.36".into(),
                                    ),
                                    ("Referer".into(), referer.clone()),
                                ],
                            },
                        )
                        .await
                        {
                            Ok(upstream) => {
                                if !(200..300).contains(&upstream.status) {
                                    last_error = Some((upstream.status, "Upstream image error".to_string()));
                                    continue;
                                }
                                let content_type = if upstream.content_type.is_empty() {
                                    "image/jpeg".to_string()
                                } else {
                                    upstream.content_type
                                };
                                if !content_type.to_ascii_lowercase().starts_with("image/") {
                                    last_error = Some((415, "Upstream response is not an image.".to_string()));
                                    continue;
                                }
                                let cache_dir = page_cache_dir.clone();
                                let cache_body = upstream.body.clone();
                                let cache_ct = content_type.clone();
                                let cache_url = image_url.clone();
                                tokio::task::spawn_blocking(move || {
                                    write_cached_page(&cache_dir, &cache_url, &cache_ct, &cache_body);
                                });
                                let resp = Response::builder()
                                    .status(200)
                                    .header("Content-Type", content_type)
                                    .header("Cache-Control", "public, max-age=86400")
                                    .header("X-Content-Type-Options", "nosniff")
                                    .body(upstream.body)
                                    .unwrap_or_else(|_| text_response(500, "Failed to build image response"));
                                responder.respond(resp);
                                return;
                            }
                            Err(err) => {
                                last_error = Some((502, format!("Proxy error: {err}")));
                            }
                        }
                    }

                    let (status, msg) = last_error.unwrap_or((502, "Proxy error".to_string()));
                    responder.respond(text_response(status, &msg));
                    return;
                }

                responder.respond(text_response(404, "Not found"));
            });
        })
        .setup(|app| {
            let data_dir = std::env::var("MANGAX_DATA_DIR")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    app.path()
                        .app_data_dir()
                        .expect("Failed to resolve Tauri app data directory")
                });

            let db = Arc::new(Database::open(data_dir).map_err(|e| {
                std::io::Error::new(std::io::ErrorKind::Other, e)
            })?);
            let registry = Arc::new(SourceRegistry::new_default().map_err(|e| {
                std::io::Error::new(std::io::ErrorKind::Other, e)
            })?);
            let security = Arc::new(SecurityService::new());
            let monitoring = Arc::new(MonitoringService::new(
                Arc::clone(&db),
                Arc::clone(&registry),
            ));
            let sync = Arc::new(SyncService::new(Arc::clone(&db)));
            sync.attach_app_handle(app.handle().clone());
            sync.start_auto_sync_loop();

            // Start background monitoring loop
            monitoring.start_background_loop(app.handle().clone());

            // Cache any remaining remote covers locally in the background
            {
                let bg_db = Arc::clone(&db);
                let bg_sec = Arc::clone(&security);
                tauri::async_runtime::spawn(async move {
                    let covers_dir = bg_db.covers_dir();
                    let _ = cache_existing_remote_covers(
                        &covers_dir,
                        &bg_sec,
                        || bg_db.list_manga_covers(),
                        |id, local_url| bg_db.update_manga_cover(id, local_url),
                    )
                    .await;
                });
            }

            app.manage(AppState {
                db,
                registry,
                security,
                monitoring,
                sync,
            });

            #[cfg(desktop)]
            let _ = setup_tray(app);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_mangas,
            commands::get_manga,
            commands::create_manga,
            commands::update_manga,
            commands::delete_manga,
            commands::refresh_manga,
            commands::get_registered_sources,
            commands::add_source,
            commands::delete_source,
            commands::preview_url,
            commands::search_mangadex,
            commands::set_chapter_read,
            commands::mark_previous_as_read,
            commands::update_preferences,
            commands::get_chapter_pages,
            commands::probe_reader,
            commands::sync_local_covers,
            commands::import_local_cover,
            commands::import_local_cover_bytes,
            commands::get_cache_stats,
            commands::clear_page_cache,
            commands::get_monitor_status,
            commands::run_monitor,
            commands::get_monitor_logs,
            commands::update_monitor_config,
            commands::get_notifications,
            commands::mark_notification_read,
            commands::clear_notifications,
            commands::get_diagnostics,
            commands::get_sync_status,
            commands::start_sync_host,
            commands::stop_sync_host,
            commands::refresh_pairing_token,
            commands::discover_sync_peers,
            commands::pair_with_device,
            commands::sync_with_device,
            commands::remove_paired_device,
            commands::update_sync_settings,
            commands::get_sync_history,
        ])
        .run(tauri::generate_context!())
        .expect("error while running MangaX application");
}
