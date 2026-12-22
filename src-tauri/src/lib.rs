// 截屏标注工具 - 库入口，注册所有 Tauri 命令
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
pub mod gif;
pub mod aux_windows;
pub mod ai_link;

use app_info::{get_app_paths, get_autostart, open_file, open_folder, open_url, set_autostart};
use capture::{
    capture_full, capture_full_base64, capture_region, capture_region_base64, close_overlay,
    copy_image_to_clipboard, auto_scroll_step, crop_frozen, files_same, list_monitors,
    open_overlay, overlay_payload, overlay_status, read_image_base64, save_canvas_png,
    stitch_files, OverlayState,
};
use store::{
    add_batch_item, clean_orphans, clear_assets, clear_batch, delete_asset, delete_assets,
    import_asset, list_assets, list_batch, remove_batch_item, remove_batch_items, save_asset,
    save_asset_as,
    set_asset_pinned,
};
use voice::transcribe::{check_whisper, save_audio_wav, save_audio_wav_in, transcribe_audio};
use voice::cloud_asr::{get_asr_config, set_asr_config};
use voice::media::transcribe_media;
use export::{export_session, pack_for_ai};
use session_notes::{
    add_mark, delete_mark, export_recording_notes, list_marks, merge_mark, transcribe_session,
    update_mark_text,
};
use platform::{
    capture_full_hidden, capture_region_preset, get_action_hotkeys, get_hotkey_info,
    get_hotkey_status, hide_tray,
    refresh_hotkeys_and_tray, save_tray_position, set_action_hotkey, set_hotkey, show_main_window,
    show_tray,
};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // 单实例：重复启动时新进程直接退出，并把已运行的主窗口唤到前台
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            platform::show_main(app);
        }))
        .manage(OverlayState(std::sync::Mutex::new(None)))
        .manage(recording::RecordingState(std::sync::Mutex::new(None)))
        .manage(recording::AudioRecordingState(std::sync::Mutex::new(None)))
        .manage(aux_windows::CountdownState(std::sync::Mutex::new(None)))
        .setup(|app| {
            // 托盘常驻 + 全局热键 Alt+A（失败不阻断启动，前端读取真实状态）
            if let Err(e) = platform::setup_tray(app) {
                eprintln!("[tray] 初始化失败: {e}");
            }
            platform::start_hotkey_listener(app.handle().clone());
            // 删除暂存区：启动清过期 + 后台每 15 秒清，60 秒到期真删
            store::trash::start_purge_thread();
            Ok(())
        })
        .on_window_event(|window, event| {
            // 主窗口点关闭时隐藏到托盘，托盘菜单「退出」才真正退出
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_app_paths,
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
            store::trash::purge_expired_trash,
            clear_batch,
            show_tray,
            hide_tray,
            save_tray_position,
            show_main_window,
            recording::check_recording_env,
            recording::start_recording,
            recording::stop_recording,
            recording::start_audio_recording,
            recording::stop_audio_recording,
            recording::audio_input_level,
            recording::recording_status,
            recording::list_recordings,
            recording::delete_recording,
            save_audio_wav_in,
            recording::set_mic_offset,
            add_mark,
            list_marks,
            update_mark_text,
            merge_mark,
            delete_mark,
            transcribe_session,
            export_recording_notes,
            drag_out::drag_out_batch,
            get_asr_config,
            set_asr_config,
            transcribe_media,
            ocr::ocr_image_base64,
            translate::translate_text,
            settings::get_settings,
            settings::set_settings,
            stickers::list_custom_stickers,
            stickers::import_sticker,
            stickers::delete_sticker,
            dialogs::pick_image_files,
            dialogs::pick_save_path,
            gif::check_gif_env,
            gif::start_gif_recording,
            aux_windows::open_countdown,
            aux_windows::cancel_countdown,
            aux_windows::trigger_flash,
            aux_windows::close_flash,
            capture_region_base64,
            capture_region_preset,
            set_asset_pinned,
            delete_assets,
            save_asset_as,
            import_asset,
            get_action_hotkeys,
            set_action_hotkey,
            refresh_hotkeys_and_tray,
            ai_link::ai_link_status,
            ai_link::ai_link_test,
            ai_link::upload_ai_link_pack,
            ai_link::cancel_ai_link_upload,
            dialogs::pick_any_file,
        ])
        .run(tauri::generate_context!())
        .expect("截屏标注工具启动失败");
}
