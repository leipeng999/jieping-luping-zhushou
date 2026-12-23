// 一键编译并换新版（开发者功能）：校验源码目录后，拉起一个可见的 MSYS2 窗口
// 执行内联 bash 脚本（不写 .bat/.ps1/.sh 文件）：等本进程退出 → 前端构建 →
// 后端编译 → 核对日志 → 两处旧 exe 改名留一代 → 复制新 exe → 重新打开。
// 任一步失败脚本停在窗口里显示原因，旧版 exe 不动。
// 注意：这是用户主动点的编译窗口，故意可见，不加 CREATE_NO_WINDOW；
// 工具内部其它子进程仍按规矩隐藏窗口。
use std::path::{Path, PathBuf};

const NODE_EXE: &str =
    r"C:\Users\Lei95\.workbuddy\binaries\node\versions\22.23.4-6\node.exe";
const MSYS_BASH: &str = r"C:\msys64\usr\bin\bash.exe";
const INSTALLED_EXE: &str = r"E:\程序\新建文件夹\截屏标注工具\screen-annotator.exe";
const PORTABLE_REL: &str = r"output\屏幕标注-v0.6.0-修复版-便携版\screen-annotator-v0.6.0-修复版.exe";

/// Windows 路径转 MSYS 路径：F:\a b\c -> /f/a b/c
fn to_msys(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        format!("/{}{}", (bytes[0] as char).to_ascii_lowercase(), &s[2..])
    } else {
        s
    }
}

/// 路径进 bash 单引号前的安全检查：拒绝能冲出引号/注入命令的字符
fn check_path_safe(label: &str, p: &Path) -> Result<(), String> {
    let s = p.to_string_lossy();
    if s.chars().any(|c| matches!(c, '\'' | '"' | '$' | '`' | ';' | '\n' | '\r')) {
        return Err(format!("{label}路径含不安全字符，已拒绝：{s}"));
    }
    Ok(())
}

#[tauri::command]
pub fn start_self_build(app: tauri::AppHandle, source_dir: String) -> Result<String, String> {
    let src = PathBuf::from(source_dir.trim());
    if !src.is_dir() {
        return Err(format!("源码目录不存在：{}", src.to_string_lossy()));
    }
    for rel in ["package.json", "build-gnu.sh", r"src-tauri\Cargo.toml"] {
        if !src.join(rel).is_file() {
            return Err(format!(
                "源码目录不对，缺少 {rel}：{}",
                src.to_string_lossy()
            ));
        }
    }
    if !Path::new(NODE_EXE).is_file() {
        return Err(format!("找不到 Node：{NODE_EXE}"));
    }
    if !Path::new(MSYS_BASH).is_file() {
        return Err(format!("找不到 MSYS2 bash：{MSYS_BASH}"));
    }
    let portable = src.join(PORTABLE_REL);
    let installed = PathBuf::from(INSTALLED_EXE);
    for (label, exe) in [("便携版", &portable), ("开始菜单版", &installed)] {
        let parent = exe.parent().unwrap_or(Path::new(""));
        if !parent.is_dir() {
            return Err(format!(
                "{label}目录不存在，无法换版：{}",
                parent.to_string_lossy()
            ));
        }
    }
    check_path_safe("源码", &src)?;
    check_path_safe("便携版", &portable)?;
    check_path_safe("开始菜单版", &installed)?;

    let script = format!(
        r#"export HOME=/c/Users/Lei95
SRC='{src}'
NODE='{node}'
PORTABLE='{portable}'
INSTALLED='{installed}'
NEW='/f/annotator_target/release/screen-annotator.exe'
fail() {{ echo; echo "=== 一键编译失败：$1 ==="; echo "旧版 exe 未动，可继续用旧版。"; echo "后端日志：F:\\annotator_build.log"; read -r -p "按回车关闭窗口..." _; exit 1; }}
echo "=== 一键编译并换新版 ==="
echo "源码：$SRC"
echo "等旧版进程退出..."
for i in $(seq 1 30); do
  if ! /c/Windows/System32/tasklist.exe 2>/dev/null | grep -qi 'screen-annotator'; then break; fi
  sleep 1
done
cd "$SRC" || fail "进不了源码目录"
echo "=== 前端构建（vue-tsc + vite）==="
"$NODE" node_modules/vue-tsc/bin/vue-tsc.js --noEmit || fail "前端类型检查没过"
"$NODE" node_modules/vite/bin/vite.js build || fail "前端构建没过"
echo "=== 后端编译（cargo release）==="
START=$(date +%s)
cd src-tauri || fail "进不了 src-tauri"
bash ../build-gnu.sh build
if grep -q '^error' /f/annotator_build.log; then fail "后端编译报错，看上面日志"; fi
if ! grep -q 'Finished.*release' /f/annotator_build.log; then fail "后端编译没正常结束，看上面日志"; fi
[ -f "$NEW" ] || fail "找不到新 exe：$NEW"
MTIME=$(stat -c %Y "$NEW")
echo "新 exe：$NEW（修改时间 $(date -d @$MTIME '+%F %T')）"
if [ "$MTIME" -lt "$START" ]; then echo "提示：exe 时间早于本次编译，多为增量无变化，继续换版。"; fi
TS=$(date +%Y%m%d-%H%M%S)
swap() {{
  local target="$1" label="$2" dir base bak
  dir=$(dirname "$target"); base=$(basename "$target" .exe); bak="$dir/$base-旧$TS.exe"
  if [ -f "$target" ]; then mv "$target" "$bak" || {{ echo "$label 旧 exe 改名失败（可能还在运行）"; return 1; }}; echo "$label 旧版已留：$bak"; fi
  if ! cp "$NEW" "$target"; then
    echo "$label 新 exe 复制失败，恢复旧版"
    [ -f "$bak" ] && mv "$bak" "$target"
    return 1
  fi
  echo "$label 已换新版：$target"
}}
swap "$PORTABLE" "便携版" || fail "便携版换版失败"
swap "$INSTALLED" "开始菜单版" || fail "开始菜单版换版失败（便携版已是新版）"
echo "=== 完成，正在打开新版 ==="
nohup "$INSTALLED" >/dev/null 2>&1 &
sleep 1
echo "新版已启动，这个窗口可以关了。"
read -r -p "按回车关闭窗口..." _
"#,
        src = to_msys(&src),
        node = to_msys(Path::new(NODE_EXE)),
        portable = to_msys(&portable),
        installed = to_msys(&installed),
    );

    let mut cmd = std::process::Command::new(MSYS_BASH);
    cmd.args(["--login", "-c", &script])
        .env("MSYSTEM", "MINGW64")
        .env("CHERE_INVOKING", "1")
        .env("HOME", r"C:\Users\Lei95");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NEW_CONSOLE：用户主动点的编译窗口，故意可见；
        // CREATE_NEW_PROCESS_GROUP：本进程退出不连带杀掉编译窗口
        cmd.creation_flags(0x00000010 | 0x00000200);
    }
    cmd.spawn()
        .map_err(|e| format!("启动编译窗口失败：{e}"))?;

    // 编译窗口已独立启动，稍等片刻让前端收到回执后本进程退出，
    // 脚本等进程退出后再换 exe，避免文件被占用。
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(900));
        app.exit(0);
    });
    Ok("编译窗口已打开，工具即将退出，编译成功会自动换新版并重新打开".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msys_path_conversion() {
        assert_eq!(
            to_msys(Path::new(r"F:\新建文件夹 (2)\截屏标注工具")),
            "/f/新建文件夹 (2)/截屏标注工具"
        );
        assert_eq!(
            to_msys(Path::new(r"E:\程序\截屏标注工具\screen-annotator.exe")),
            "/e/程序/截屏标注工具/screen-annotator.exe"
        );
    }

    #[test]
    fn unsafe_path_rejected() {
        assert!(check_path_safe("源码", Path::new(r"F:\a'b")).is_err());
        assert!(check_path_safe("源码", Path::new(r"F:\a$(rm)")).is_err());
        assert!(check_path_safe("源码", Path::new(r"F:\新建文件夹 (2)\工具")).is_ok());
    }
}
