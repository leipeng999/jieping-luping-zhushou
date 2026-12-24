fn main() {
    // 图标必须从英文绝对路径读取：源码目录含中文，windres 打开
    // 包内 icons/icon.ico 会报 Invalid argument。换图标时要同步
    // src-tauri/icons/ 与 F:/annotator_target/icons/ 两处，实际嵌入读后者。
    println!("cargo:rerun-if-changed=F:/annotator_target/icons/icon.ico");
    println!("cargo:rerun-if-changed=F:/annotator_target/icons/icon.png");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=icons/icon.png");
    println!("cargo:rerun-if-changed=tauri.conf.json");
    tauri_build::build()
}
