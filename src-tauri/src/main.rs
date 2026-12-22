// 程序入口：Tauri v2 桌面应用
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    screen_annotator_lib::run()
}
