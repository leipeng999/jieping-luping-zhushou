// 截屏助手 - 库入口，注册所有 Tauri 命令
pub mod app_info;
pub mod capture;
pub mod store;
pub mod voice;
pub mod export;
pub mod recording;
pub mod session_notes;
pub mod platform;
pub mod drag_out;
pub mod ocr;
pub mod tc3;
pub mod translate;
pub mod settings;
pub mod stickers;
pub mod dialogs;
pub mod aux_windows;
pub mod ai_link;
pub mod openai_compat;
pub mod barcode;
pub mod pin;
pub mod api_test;

use app_info::{
    clear_app_log, get_app_paths, get_autostart, open_app_log_dir, open_file, open_folder,
    open_url, read_app_log, set_autostart, write_app_log,
};
use capture::{
    capture_full, capture_full_base64, capture_region, capture_region_base64, close_overlay,
    copy_image_to_clipboard, auto_scroll_step, crop_frozen, files_same, list_monitors,
    open_overlay, overlay_payload, overlay_ready, overlay_status, read_image_base64, read_thumb_base64, save_canvas_png,
    stitch_files, OverlayState,
};
use store::{
    add_batch_item, clean_orphans, clear_assets, clear_batch, delete_asset, delete_assets,
    import_asset, list_assets, list_batch, remove_batch_item, remove_batch_items, save_asset,
    save_asset_as,
    set_asset_pinned,
    rename_history_file,
};
use voice::transcribe::{check_whisper, save_audio_wav, save_audio_wav_in, transcribe_audio};
use voice::cloud_asr::{get_asr_config, set_asr_config};
use voice::media::transcribe_media;
use export::{export_session, pack_for_ai};
use session_notes::{
    add_mark, copy_cut_segment, cut_mark_segments, delete_cut_segment, delete_mark,
    export_recording_notes, list_cut_segments, list_marks, merge_mark, update_cut_segment,
    transcribe_session,
    update_mark_text,
};
use platform::{
    capture_full_hidden, capture_region_preset, hide_region_preview, region_preview_heartbeat, region_preview_payload,
    show_region_preview, get_action_hotkeys, get_hotkey_info,
    close_main_window, close_tray, get_hotkey_status, hide_tray, load_editor_draft,
    main_window_exists, queue_main_intent, refresh_hotkeys_and_tray, save_editor_draft,
    save_tray_position, set_action_hotkey, set_hotkey, show_main_window,
    show_tray, take_main_intents, tray_visible,
};
use tauri::Manager as _;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // 单实例：重复启动时新进程直接退出，并把已运行的预览小窗唤到前台（低内存：不建主窗）
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            let app2 = app.clone();
            tauri::async_runtime::spawn(async move {
                let _ = platform::show_tray(app2, Some(true)).await;
            });
        }))
        .manage(OverlayState(std::sync::Mutex::new(None)))
        .manage(recording::RecordingState(std::sync::Mutex::new(None)))
        .manage(recording::AudioRecordingState(std::sync::Mutex::new(None)))
        .manage(aux_windows::CountdownState(std::sync::Mutex::new(None)))
        .manage(aux_windows::LongBarState(std::sync::Mutex::new(aux_windows::LongBarStatus::default())))
        .manage(pin::PinState(std::sync::Mutex::new(std::collections::HashMap::new())))
        .setup(|app| {
            // 托盘常驻 + 全局热键 Alt+A（失败不阻断启动，前端读取真实状态）
            if let Err(e) = platform::setup_tray(app) {
                eprintln!("[tray] 初始化失败: {e}");
                app_info::write_log("错误", "托盘", &format!("初始化失败: {e}"));
            }
            platform::start_hotkey_listener(app.handle().clone());
            // 删除暂存区：启动清过期 + 后台每 15 秒清，60 秒到期真删
            store::trash::start_purge_thread();
            // 低内存流程：启动只开预览小窗+托盘，主窗不存在，用时再建
            let app2 = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let _ = platform::show_tray(app2, Some(true)).await;
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // 窗口真销毁后再刷托盘菜单：关小窗时菜单若在销毁前重建，文案会停在
            // 「关闭小窗」与真实状态不符（2026-12-24 真机）；销毁完成刷一次兜底。
            if matches!(window.label(), "tray" | "main")
                && matches!(event, tauri::WindowEvent::Destroyed)
            {
                platform::refresh_tray_menu(window.app_handle());
            }
            // 主窗点右上角关闭：先拦下通知前端存标注草稿，前端随后调
            // close_main_window("icon") 真销毁主窗+小窗、只留托盘；
            // 程序主动关（回小窗/只留托盘）已放行则直接关。3 秒没回音强制关，防卡死。
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    if platform::allow_main_close() {
                        return;
                    }
                    api.prevent_close();
                    let app = window.app_handle().clone();
                    use tauri::Emitter as _;
                    let _ = app.emit_to("main", "main-close-requested", ());
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_secs(3));
                        if app.get_webview_window("main").is_some() {
                            platform::close_main_window(app, "icon".into());
                        }
                    });
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_app_paths,
            write_app_log,
            read_app_log,
            clear_app_log,
            open_app_log_dir,
            open_folder,
            open_file,
            open_url,
            get_autostart,
            set_autostart,
            capture_region,
            capture_full,
            capture_full_base64,
            capture_full_hidden,
            read_image_base64,
            read_thumb_base64,
            copy_image_to_clipboard,
            save_canvas_png,
            stitch_files,
            list_monitors,
            list_assets,
            save_asset,
            delete_asset,
            clear_assets,
            clean_orphans,
            check_whisper,
            save_audio_wav,
            transcribe_audio,
            export_session,
            pack_for_ai,
            get_hotkey_status,
            get_hotkey_info,
            set_hotkey,
            open_overlay,
            overlay_payload,
            overlay_ready,
            crop_frozen,
            close_overlay,
            overlay_status,
            auto_scroll_step,
            files_same,
            list_batch,
            add_batch_item,
            remove_batch_item,
            remove_batch_items,
            store::trash::undo_trash,
            store::trash::confirm_trash,
            store::trash::purge_expired_trash,
            clear_batch,
            show_tray,
            hide_tray,
            close_tray,
            save_tray_position,
            tray_visible,
            show_main_window,
            recording::check_recording_env,
            recording::start_recording,
            recording::stop_recording,
            recording::pause_recording,
            recording::resume_recording,
            recording::stop_recording_bar,
            recording::recording_bar_status,
            recording::set_recording_audio,
            recording::start_audio_recording,
            recording::stop_audio_recording,
            recording::audio_input_level,
            recording::recording_status,
            recording::list_recordings,
            recording::delete_recording,
            save_audio_wav_in,
            recording::set_mic_offset,
            add_mark,
            cut_mark_segments,
            list_cut_segments,
            update_cut_segment,
            delete_cut_segment,
            copy_cut_segment,
            list_marks,
            update_mark_text,
            merge_mark,
            delete_mark,
            transcribe_session,
            export_recording_notes,
            drag_out::drag_out_batch,
            drag_out::drag_out_paths,
            drag_out::copy_files_to_clipboard,
            get_asr_config,
            set_asr_config,
            transcribe_media,
            ocr::ocr_image_base64,
            translate::translate_text,
            translate::translate_texts,
            settings::get_settings,
            settings::set_settings,
            settings::set_content_protection,
            stickers::list_custom_stickers,
            stickers::import_sticker,
            stickers::delete_sticker,
            dialogs::pick_image_files,
            dialogs::pick_save_path,
            aux_windows::open_countdown,
            aux_windows::cancel_countdown,
            aux_windows::trigger_flash,
            aux_windows::close_flash,
            aux_windows::show_long_bar,
            aux_windows::update_long_bar,
            aux_windows::hide_long_bar,
            aux_windows::long_bar_status,
            capture_region_base64,
            capture_region_preset,
            show_region_preview,
            hide_region_preview,
            region_preview_heartbeat,
            region_preview_payload,
            set_asset_pinned,
            delete_assets,
            rename_history_file,
            save_asset_as,
            import_asset,
            get_action_hotkeys,
            set_action_hotkey,
            refresh_hotkeys_and_tray,
            ai_link::ai_link_status,
            ai_link::ai_link_test,
            ai_link::upload_ai_link_pack,
            ai_link::pack_transcript_info,
            queue_main_intent,
            take_main_intents,
            main_window_exists,
            close_main_window,
            save_editor_draft,
            load_editor_draft,
            ai_link::cancel_ai_link_upload,
            ai_link::list_pack_history,
            ai_link::delete_pack_history,
            ai_link::clear_pack_history,
            dialogs::pick_any_file,
            openai_compat::test_openai_compat,
            api_test::test_api_sample,
            barcode::decode_barcode_image_base64,
            pin::pin_image,
            pin::pin_payload,
            pin::close_pin,
            pin::lock_pin,
            pin::unlock_pin,
            pin::pin_clipboard_image,
        ])
        .build(tauri::generate_context!())
        .expect("截屏助手启动失败")
        .run(|_app, event| {
            // 低内存流程：窗口全关（只剩托盘）不退出；托盘「退出」走 app.exit(0) 带 code 放行
            if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
        });
}
