// N6/N7 长截图拼接引擎：竖向 + 横向拼接、偏移检测、逐拼缝手动 1px 微调、
// 透明缺口扫描/补齐、疑似漏滚拼缝带输出（供 UI 高亮）
use base64::Engine;
use image::{imageops::{crop_imm, overlay}, Rgba, RgbaImage};
use serde::Serialize;
use std::io::Cursor;
use std::sync::{Arc, Mutex, OnceLock};

/// 拼接方向
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Vertical,
    Horizontal,
    /// 中途换向的二维拼接（向下接完再向左等），成品是 L 形摆放
    Mixed,
}

impl Direction {
    pub fn parse(s: Option<&str>) -> Result<Self, String> {
        match s.unwrap_or("vertical").trim().to_ascii_lowercase().as_str() {
            "vertical" | "v" | "" => Ok(Direction::Vertical),
            "horizontal" | "h" => Ok(Direction::Horizontal),
            "mixed" => Ok(Direction::Mixed),
            other => Err(format!("不支持的拼接方向: {}（仅支持 vertical / horizontal / mixed）", other)),
        }
    }
}

/// 自动检测到的最小可信重叠；低于该值标记 suspect（疑似重复网格/空白页导致匹配不可靠）
const MIN_TRUSTED_OVERLAP: u32 = 8;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeamInfo {
    pub index: usize,
    /// 拼缝（重叠带起点）在成品长图主方向上的坐标：竖向为 y，横向为 x
    pub pos: u32,
    /// 手动微调后的实际重叠像素
    pub overlap: u32,
    /// 自动检测出的重叠像素
    pub auto_overlap: u32,
    /// 自动匹配不可靠（重叠 < 8px 或 0），提示用户手动 1px 微调
    pub suspect: bool,
    /// 该拼缝的轴向："vertical"（上下接）/ "horizontal"（左右接），中途换向时逐缝不同
    pub axis: String,
    /// 拼缝重叠带在成品图中的矩形（供 UI 精确高亮，L 形拼接时不横贯全图）
    pub seam_x: u32,
    pub seam_y: u32,
    pub seam_w: u32,
    pub seam_h: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GapRegion {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// "transparent" 透明未覆盖区（已补齐，高亮原位置） | "seam" 疑似漏滚/未覆盖拼缝带
    pub kind: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StitchResult {
    pub data_url: String,
    pub saved_path: String,
    pub width: u32,
    pub height: u32,
    pub screens: usize,
    pub overlaps: Vec<u32>,
    pub direction: Direction,
    pub seams: Vec<SeamInfo>,
    pub gaps: Vec<GapRegion>,
}

/// 行/列签名：均匀采样 96 个像素。整带匹配用，单行探针在表格里必误判——
/// Excel 每行等高、网格线/空白行到处相同，最后一行探针会匹配到错误行，
/// 步进算小了就整段重复行（2026-12-24 费用表真机 12-04~12-08 多段重复）。
fn row_sig(img: &RgbaImage, y: u32) -> Vec<[u8; 3]> {
    let w = img.width().max(1);
    (0..96).map(|k| {
        let x = ((k as u64 * w as u64) / 96).min(w as u64 - 1) as u32;
        let px = img.get_pixel(x, y);
        [px[0], px[1], px[2]]
    }).collect()
}
fn col_sig(img: &RgbaImage, x: u32) -> Vec<[u8; 3]> {
    let h = img.height().max(1);
    (0..96).map(|k| {
        let y = ((k as u64 * h as u64) / 96).min(h as u64 - 1) as u32;
        let px = img.get_pixel(x, y);
        [px[0], px[1], px[2]]
    }).collect()
}
/// 签名相似度：只数有信息像素（任一非近白），白底占大头时不稀释错位；
/// 全白签名回退精确相等率。
fn sig_score(a: &[[u8; 3]], b: &[[u8; 3]]) -> f64 {
    let mut info = 0u64;
    let mut info_same = 0u64;
    let mut same = 0u64;
    for (pa, pb) in a.iter().zip(b.iter()) {
        let eq = pa == pb;
        if eq { same += 1; }
        let informative = pa.iter().any(|&c| c < 245) || pb.iter().any(|&c| c < 245);
        if informative {
            info += 1;
            if eq { info_same += 1; }
        }
    }
    if info >= 8 {
        info_same as f64 / info as f64
    } else if a.is_empty() {
        0.0
    } else {
        same as f64 / a.len() as f64
    }
}

/// 整带重叠匹配：候选重叠 ov 的得分 = a 尾部 ov 行与 b 头部 ov 行逐行签名
/// 相似度均值（采样至多 48 对行）。取达标候选中最大的 ov——周期网格下
/// ov-行高、ov-2*行高也对齐，最大者才是真重叠，步进才不算小。
fn band_overlap(a_sigs: &[Vec<[u8; 3]>], b_sigs: &[Vec<[u8; 3]>], threshold: f64, max_overlap: u32) -> (usize, f64) {
    let a_len = a_sigs.len();
    let limit = (max_overlap as usize).min(b_sigs.len().saturating_sub(1)).min(a_len.saturating_sub(1));
    if limit < 8 { return (0, 0.0); }
    let mut scores: Vec<f64> = vec![0.0; limit + 1];
    let mut best = 0.0f64;
    for ov in 8..=limit {
        let step = (ov / 48).max(1);
        let mut sum = 0.0;
        let mut n = 0u32;
        let mut k = 0usize;
        while k < ov {
            sum += sig_score(&a_sigs[a_len - ov + k], &b_sigs[k]);
            n += 1;
            k += step;
        }
        let sc = if n > 0 { sum / n as f64 } else { 0.0 };
        scores[ov] = sc;
        if sc > best { best = sc; }
    }
    if best < threshold { return (0, best); }
    let mut chosen = 0usize;
    for ov in 8..=limit {
        if scores[ov] >= threshold && scores[ov] >= best - 0.003 {
            chosen = ov;
        }
    }
    (chosen, scores[chosen])
}

/// 滚动截图场景（竖向）：后一张 b 的顶部与前一张 a 的底部重叠。
/// 返回重叠高度 ov：b 的第 0..ov 行与 a 重复，拼接时丢弃。
pub fn find_overlap(a: &RgbaImage, b: &RgbaImage, threshold: f64, max_overlap: u32) -> usize {
    find_overlap_scored(a, b, threshold, max_overlap).0
}
pub fn find_overlap_scored(a: &RgbaImage, b: &RgbaImage, threshold: f64, max_overlap: u32) -> (usize, f64) {
    if a.width().min(b.width()) < 10 || a.height() < 2 || b.height() < 2 { return (0, 0.0); }
    // a 只需尾部 max_overlap 行签名（result 累积很高时不全算）
    let tail = (max_overlap as usize).min(a.height() as usize);
    let a_sigs: Vec<_> = ((a.height() as usize - tail)..a.height() as usize)
        .map(|y| row_sig(a, y as u32)).collect();
    let b_sigs: Vec<_> = (0..b.height()).map(|y| row_sig(b, y)).collect();
    band_overlap(&a_sigs, &b_sigs, threshold, max_overlap)
}

/// 横向滚动场景：后一张 b 的左侧与前一张 a 的右侧重叠。
pub fn find_overlap_horizontal(a: &RgbaImage, b: &RgbaImage, threshold: f64, max_overlap: u32) -> usize {
    find_overlap_horizontal_scored(a, b, threshold, max_overlap).0
}
pub fn find_overlap_horizontal_scored(a: &RgbaImage, b: &RgbaImage, threshold: f64, max_overlap: u32) -> (usize, f64) {
    if a.height().min(b.height()) < 10 || a.width() < 2 || b.width() < 2 { return (0, 0.0); }
    let tail = (max_overlap as usize).min(a.width() as usize);
    let a_sigs: Vec<_> = ((a.width() as usize - tail)..a.width() as usize)
        .map(|x| col_sig(a, x as u32)).collect();
    let b_sigs: Vec<_> = (0..b.width()).map(|x| col_sig(b, x)).collect();
    band_overlap(&a_sigs, &b_sigs, threshold, max_overlap)
}

pub fn find_overlap_dir(a: &RgbaImage, b: &RgbaImage, dir: Direction, threshold: f64, max_overlap: u32) -> usize {
    match dir {
        Direction::Vertical | Direction::Mixed => find_overlap(a, b, threshold, max_overlap),
        Direction::Horizontal => find_overlap_horizontal(a, b, threshold, max_overlap),
    }
}

/// 冻结标题/表头去重（2026-12-24 费用表真机）：Excel 冻结行、网页吸顶栏在每屏
/// 顶部位置完全相同，旧拼接只找底部重叠行，把每屏标题+表头当新内容重复拼。
/// 检测两帧顶部逐行相同的固定带：至少 12px、不超过帧高 40%、带内有真实内容行，
/// 且带后第一行已不同（整帧相同/大面积重复纹理不算冻结带，防误裁）。
fn frozen_top_band(a: &RgbaImage, b: &RgbaImage) -> u32 {
    let h = a.height().min(b.height());
    let w = a.width().min(b.width());
    if h < 40 || w < 10 { return 0; }
    let cap = (h as f64 * 0.40) as u32;
    let step = (w / 800).max(1);
    let mut band = 0u32;
    let mut content_rows = 0u32;
    while band < cap {
        let mut same = 0u64;
        let mut total = 0u64;
        let mut non_white = 0u64;
        let mut x = 0u32;
        while x < w {
            let pa = a.get_pixel(x, band);
            let pb = b.get_pixel(x, band);
            if pa[0] == pb[0] && pa[1] == pb[1] && pa[2] == pb[2] { same += 1; }
            if pa[0] < 245 || pa[1] < 245 || pa[2] < 245 { non_white += 1; }
            total += 1;
            x += step;
        }
        if total == 0 || (same as f64 / total as f64) < 0.99 { break; }
        if non_white * 200 > total { content_rows += 1; } // >0.5% 非白像素才算内容行
        band += 1;
    }
    if band < 12 || band >= cap || content_rows < 3 { 0 } else { band }
}

/// 横向版：冻结左列（Excel 冻结列/侧边栏）逐列相同固定带。
fn frozen_left_band(a: &RgbaImage, b: &RgbaImage) -> u32 {
    let w = a.width().min(b.width());
    let h = a.height().min(b.height());
    if w < 40 || h < 10 { return 0; }
    let cap = (w as f64 * 0.40) as u32;
    let step = (h / 800).max(1);
    let mut band = 0u32;
    let mut content_cols = 0u32;
    while band < cap {
        let mut same = 0u64;
        let mut total = 0u64;
        let mut non_white = 0u64;
        let mut y = 0u32;
        while y < h {
            let pa = a.get_pixel(band, y);
            let pb = b.get_pixel(band, y);
            if pa[0] == pb[0] && pa[1] == pb[1] && pa[2] == pb[2] { same += 1; }
            if pa[0] < 245 || pa[1] < 245 || pa[2] < 245 { non_white += 1; }
            total += 1;
            y += step;
        }
        if total == 0 || (same as f64 / total as f64) < 0.99 { break; }
        if non_white * 200 > total { content_cols += 1; }
        band += 1;
    }
    if band < 12 || band >= cap || content_cols < 3 { 0 } else { band }
}

fn crop_top(img: &RgbaImage, band: u32) -> RgbaImage {
    if band == 0 || band >= img.height() { img.clone() }
    else { crop_imm(img, 0, band, img.width(), img.height() - band).to_image() }
}
fn crop_left(img: &RgbaImage, band: u32) -> RgbaImage {
    if band == 0 || band >= img.width() { img.clone() }
    else { crop_imm(img, band, 0, img.width() - band, img.height()).to_image() }
}

/// 核心拼接：按方向拼接任意张图，支持逐拼缝手动微调（adjusts[i] 为第 i 处拼缝重叠的像素增量，
/// 单位 1px，可正可负；最终重叠会钳制在 [0, min(前图主尺寸, 后图主尺寸)-1]）。
/// 返回成品图与每处拼缝信息（含自动重叠、实际重叠、疑似标记）。
pub fn stitch_with_adjust(
    images: &[RgbaImage],
    threshold: f64,
    dir: Direction,
    adjusts: &[i32],
) -> Result<(RgbaImage, Vec<SeamInfo>), String> {
    if images.is_empty() { return Err("没有可拼接的图".into()); }
    if images.len() == 1 {
        return Ok((images[0].clone(), vec![]));
    }
    let mut result = images[0].clone();
    let mut seams: Vec<SeamInfo> = Vec::with_capacity(images.len() - 1);

    for (i, next_orig) in images[1..].iter().enumerate() {
        // 冻结标题/表头只保留第一屏的：后续屏先裁掉与首屏相同的顶部/左侧固定带，
        // 再做重叠检测（result 顶部就是首屏顶部，与每屏固定带逐行相同）
        let cropped;
        let next: &RgbaImage = match dir {
            Direction::Horizontal => {
                let band = frozen_left_band(&images[0], next_orig);
                if band > 0 { cropped = crop_left(next_orig, band); &cropped } else { next_orig }
            }
            _ => {
                let band = frozen_top_band(&images[0], next_orig);
                if band > 0 { cropped = crop_top(next_orig, band); &cropped } else { next_orig }
            }
        };
        let (prev_main, next_main) = match dir {
            Direction::Vertical | Direction::Mixed => (result.height(), next.height()),
            Direction::Horizontal => (result.width(), next.width()),
        };
        let auto_ov = find_overlap_dir(&result, next, dir, threshold, prev_main.min(next_main)) as u32;
        let delta = adjusts.get(i).copied().unwrap_or(0) as i64;
        let max_ov = prev_main.min(next_main).saturating_sub(1) as i64;
        let ov = (auto_ov as i64 + delta).clamp(0, max_ov.max(0)) as u32;

        let (combined, seam_pos, seam_rect) = match dir {
            Direction::Vertical => {
                let new_h = prev_main + next_main - ov;
                let w = result.width().max(next.width());
                let mut combined = RgbaImage::new(w, new_h);
                overlay(&mut combined, &result, 0, 0);
                overlay(&mut combined, next, 0, (prev_main - ov) as i64);
                (combined, prev_main - ov, (0, prev_main - ov, w, ov))
            }
            Direction::Horizontal => {
                let new_w = prev_main + next_main - ov;
                let h = result.height().max(next.height());
                let mut combined = RgbaImage::new(new_w, h);
                overlay(&mut combined, &result, 0, 0);
                overlay(&mut combined, next, (prev_main - ov) as i64, 0);
                (combined, prev_main - ov, (prev_main - ov, 0, ov, h))
            }
            // Mixed 只走 stitch_2d，不进单方向拼接；这里按竖向兜底防 panic
            Direction::Mixed => {
                let new_h = prev_main + next_main - ov;
                let w = result.width().max(next.width());
                let mut combined = RgbaImage::new(w, new_h);
                overlay(&mut combined, &result, 0, 0);
                overlay(&mut combined, next, 0, (prev_main - ov) as i64);
                (combined, prev_main - ov, (0, prev_main - ov, w, ov))
            }
        };
        seams.push(SeamInfo {
            index: i,
            pos: seam_pos,
            overlap: ov,
            auto_overlap: auto_ov,
            suspect: auto_ov < MIN_TRUSTED_OVERLAP,
            axis: if dir == Direction::Horizontal { "horizontal".into() } else { "vertical".into() },
            seam_x: seam_rect.0,
            seam_y: seam_rect.1,
            seam_w: seam_rect.2,
            seam_h: seam_rect.3,
        });
        result = combined;
    }
    Ok((result, seams))
}

/// 单步滚动方向（采集时每两帧之间实际滚的方向，中途换向逐段记录）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollDir {
    Up,
    Down,
    Left,
    Right,
}

impl ScrollDir {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "up" => Ok(ScrollDir::Up),
            "down" => Ok(ScrollDir::Down),
            "left" => Ok(ScrollDir::Left),
            "right" => Ok(ScrollDir::Right),
            other => Err(format!("不支持的滚动方向: {}（仅支持 up / down / left / right）", other)),
        }
    }
    pub fn is_vertical(&self) -> bool {
        matches!(self, ScrollDir::Up | ScrollDir::Down)
    }
}

/// 二维拼接（中途换向）：dirs[i] 是第 i 帧到第 i+1 帧的滚动方向。
/// 每帧按「帧尺寸 - 自动检测重叠」算出相对上一帧的偏移（下:+y 上:-y 右:+x 左:-x）；
/// 换轴（向下→向右等）视为新列/新行：交叉轴回到上一段起点对齐（采集端换向后
/// 先自动回顶部/最左），横向内容拼在纵向段右侧行对齐，不接在最下方。
/// 同轴后续帧先裁冻结标题/表头带，表头只出现一次。未覆盖区填白底。
/// 暂停时手动滚动的位移只要与上一帧仍有重叠，也会被重叠检测吸收进偏移。
pub fn stitch_2d(
    images: &[RgbaImage],
    dirs: &[ScrollDir],
    adjusts: &[i32],
    threshold: f64,
) -> Result<(RgbaImage, Vec<SeamInfo>), String> {
    if images.len() < 2 {
        return Err("至少需要 2 张截图才能拼接".into());
    }
    if dirs.len() != images.len() - 1 {
        return Err(format!(
            "方向段数 {} 与帧数 {} 对不上（应为帧数-1）",
            dirs.len(),
            images.len()
        ));
    }
    // 预处理冻结带：同轴续滚的后续帧裁掉与上一帧相同的顶部/左侧固定带
    // （标题+表头只在每列/每行第一帧保留）。换轴的第一帧不裁——它是新列/新行
    // 的表头延伸，拼在右侧/下方与首列行对齐。
    let mut frames: Vec<RgbaImage> = Vec::with_capacity(images.len());
    frames.push(images[0].clone());
    for (i, dir) in dirs.iter().enumerate() {
        let next = &images[i + 1];
        let axis_change = i > 0 && dirs[i - 1].is_vertical() != dir.is_vertical();
        let prepped = if axis_change {
            next.clone()
        } else if dir.is_vertical() {
            crop_top(next, frozen_top_band(&images[i], next))
        } else {
            crop_left(next, frozen_left_band(&images[i], next))
        };
        frames.push(prepped);
    }
    // 每帧左上角在内容坐标系中的位置（第一帧为原点）
    let mut positions: Vec<(i64, i64)> = vec![(0, 0)];
    // 拼缝中间信息：(轴向, 重叠带原点x, 原点y, 带宽, 带高, ov, auto_ov)
    let mut seam_tmp: Vec<(bool, i64, i64, u32, u32, u32, u32)> = Vec::with_capacity(dirs.len());
    // 当前段第一帧下标：换轴时新列/新行与上一段第一帧对齐（采集端换向后先自动
    // 回到顶部/最左再横滚，见前端 pendingReturn；旧拼法把横向段接在纵向段
    // 最下方，截到的是底部空白，2026-12-24 费用表真机）
    let mut seg_start = 0usize;
    for (i, dir) in dirs.iter().enumerate() {
        let axis_change = i > 0 && dirs[i - 1].is_vertical() != dir.is_vertical();
        // 换轴两种实际走法都要对（2026-12-24 真机右→下未过）：
        // ①回起点开新列/新行（下→右回顶部、右→下回最左，采集端自动回位）；
        // ②不回位、原地拐弯（右→下沿右列向下、下→右沿底行向右，
        //   自动回位失败或手动滚动时就是这种）。
        // 旧逻辑只按①摆放且换轴帧不裁冻结带：②时下行帧被摆回左列与
        // 左列内容重叠、右列被截（Account 只剩 6/540），标题表头重复一遍。
        // 现在两种假设各算整带匹配分，取高者；换轴帧按所选参照裁冻结带。
        let (auto_ov, main, base_pos) = if axis_change {
            let eval = |ref_idx: usize| -> (u32, f64, u32, RgbaImage) {
                let raw_next = &images[i + 1];
                let cropped = if dir.is_vertical() {
                    crop_top(raw_next, frozen_top_band(&images[ref_idx], raw_next))
                } else {
                    crop_left(raw_next, frozen_left_band(&images[ref_idx], raw_next))
                };
                let prev = &frames[ref_idx];
                let (ov, score, main) = match dir {
                    ScrollDir::Down => {
                        let (o, sc) = find_overlap_scored(prev, &cropped, threshold, prev.height().min(cropped.height()));
                        (o as u32, sc, prev.height())
                    }
                    ScrollDir::Up => {
                        let (o, sc) = find_overlap_scored(&cropped, prev, threshold, prev.height().min(cropped.height()));
                        (o as u32, sc, prev.height())
                    }
                    ScrollDir::Right => {
                        let (o, sc) = find_overlap_horizontal_scored(prev, &cropped, threshold, prev.width().min(cropped.width()));
                        (o as u32, sc, prev.width())
                    }
                    ScrollDir::Left => {
                        let (o, sc) = find_overlap_horizontal_scored(&cropped, prev, threshold, prev.width().min(cropped.width()));
                        (o as u32, sc, prev.width())
                    }
                };
                (ov, score, main, cropped)
            };
            let (ov_r, sc_r, main_r, crop_r) = eval(seg_start);
            let (ov_c, sc_c, main_c, crop_c) = eval(i);
            // 同分优先回起点（采集端默认自动回位）
            if sc_c > sc_r + 0.01 {
                frames[i + 1] = crop_c;
                (ov_c, main_c, positions[i])
            } else {
                frames[i + 1] = crop_r;
                (ov_r, main_r, positions[seg_start])
            }
        } else {
            let prev = &frames[i];
            let next = &frames[i + 1];
            let (ov, main) = match dir {
                ScrollDir::Down => (
                    find_overlap(prev, next, threshold, prev.height().min(next.height())) as u32,
                    // 步进以裁后上一帧高为准：首帧含表头步 H-ov，后续裁后帧步 (H-带)-ov
                    prev.height(),
                ),
                ScrollDir::Up => (
                    find_overlap(next, prev, threshold, prev.height().min(next.height())) as u32,
                    prev.height(),
                ),
                ScrollDir::Right => (
                    find_overlap_horizontal(prev, next, threshold, prev.width().min(next.width())) as u32,
                    prev.width(),
                ),
                ScrollDir::Left => (
                    find_overlap_horizontal(next, prev, threshold, prev.width().min(next.width())) as u32,
                    prev.width(),
                ),
            };
            (ov, main, positions[i])
        };
        let delta = adjusts.get(i).copied().unwrap_or(0) as i64;
        let max_ov = main.saturating_sub(1) as i64;
        let ov = (auto_ov as i64 + delta).clamp(0, max_ov.max(0)) as u32;
        let step = (main as i64 - ov as i64).max(1);
        let (bx, by) = base_pos;
        let (nx, ny) = match dir {
            ScrollDir::Down => (bx, by + step),
            ScrollDir::Up => (bx, by - step),
            ScrollDir::Right => (bx + step, by),
            ScrollDir::Left => (bx - step, by),
        };
        let next = &frames[i + 1];
        positions.push((nx, ny));
        let rect = match dir {
            ScrollDir::Down => (nx, ny, next.width(), ov),
            ScrollDir::Up => (nx, by, next.width(), ov),
            ScrollDir::Right => (nx, ny, ov, next.height()),
            ScrollDir::Left => (bx, ny, ov, next.height()),
        };
        seam_tmp.push((dir.is_vertical(), rect.0, rect.1, rect.2, rect.3, ov, auto_ov));
        if axis_change {
            seg_start = i + 1;
        }
    }
    let min_x = positions.iter().map(|p| p.0).min().unwrap_or(0);
    let min_y = positions.iter().map(|p| p.1).min().unwrap_or(0);
    let max_x = positions
        .iter()
        .zip(frames.iter())
        .map(|(p, im)| p.0 + im.width() as i64)
        .max()
        .unwrap_or(0);
    let max_y = positions
        .iter()
        .zip(frames.iter())
        .map(|(p, im)| p.1 + im.height() as i64)
        .max()
        .unwrap_or(0);
    let w = (max_x - min_x).max(1);
    let h = (max_y - min_y).max(1);
    if w > 30_000 || h > 30_000 || w.saturating_mul(h) > 400_000_000 {
        return Err(format!("拼接画布过大（{}×{}），请减少帧数后重试", w, h));
    }
    // 白底：L 形空白区保持白色，不涂抹边缘颜色
    let mut canvas = RgbaImage::from_pixel(w as u32, h as u32, Rgba([255, 255, 255, 255]));
    for (im, (x, y)) in frames.iter().zip(positions.iter()) {
        overlay(&mut canvas, im, x - min_x, y - min_y);
    }
    let seams = seam_tmp
        .into_iter()
        .enumerate()
        .map(|(i, (vertical, rx, ry, rw, rh, ov, auto_ov))| SeamInfo {
            index: i,
            pos: if vertical { (ry - min_y).max(0) as u32 } else { (rx - min_x).max(0) as u32 },
            overlap: ov,
            auto_overlap: auto_ov,
            suspect: auto_ov < MIN_TRUSTED_OVERLAP,
            axis: if vertical { "vertical".into() } else { "horizontal".into() },
            seam_x: (rx - min_x).max(0) as u32,
            seam_y: (ry - min_y).max(0) as u32,
            seam_w: rw,
            seam_h: rh,
        })
        .collect();
    Ok((canvas, seams))
}

/// 竖向拼接并返回每处重叠高度。每张相邻图之间自动检测重叠区并对齐。
pub fn stitch_vertical_detail(
    images: &[RgbaImage],
    threshold: f64,
) -> Result<(RgbaImage, Vec<u32>), String> {
    let (img, seams) = stitch_with_adjust(images, threshold, Direction::Vertical, &[])?;
    Ok((img, seams.into_iter().map(|s| s.overlap).collect()))
}

/// 竖向拼接多张图，返回无缝长图
pub fn stitch_vertical(images: &[RgbaImage], threshold: f64) -> Result<RgbaImage, String> {
    stitch_vertical_detail(images, threshold).map(|(img, _)| img)
}

/// 横向拼接多张图，返回无缝长图
pub fn stitch_horizontal(images: &[RgbaImage], threshold: f64) -> Result<RgbaImage, String> {
    let (img, _) = stitch_with_adjust(images, threshold, Direction::Horizontal, &[])?;
    Ok(img)
}

/// 扫描拼接结果中的透明（alpha==0）未覆盖区，按行带合并成矩形区域。
/// 返回矩形按 (y, x) 排序，最多保留 256 个（超出合并到最后一个，避免异常图拖垮 UI）。
pub fn detect_transparent_gaps(img: &RgbaImage) -> Vec<GapRegion> {
    let (w, h) = img.dimensions();
    let mut gaps: Vec<GapRegion> = Vec::new();
    if w == 0 || h == 0 { return gaps; }
    // 正在延续的透明行带：(x0, x1, y_start)
    let mut active: Vec<(u32, u32, u32)> = Vec::new();

    fn close(gaps: &mut Vec<GapRegion>, x0: u32, x1: u32, y0: u32, y1: u32) {
        if x1 > x0 && y1 > y0 {
            if gaps.len() < 256 {
                gaps.push(GapRegion { x: x0, y: y0, w: x1 - x0, h: y1 - y0, kind: "transparent".into() });
            } else if let Some(last) = gaps.last_mut() {
                // 超量时并入最后一个区域的纵向范围
                let bottom = last.y + last.h;
                if y1 > bottom { last.h = y1 - last.y; }
            }
        }
    }

    for y in 0..h {
        // 计算当前行的透明连续段（较长段才计缺口，避免抗锯齿 1px 误报）
        let mut runs: Vec<(u32, u32)> = Vec::new();
        let mut x = 0u32;
        while x < w {
            if img.get_pixel(x, y)[3] == 0 {
                let x0 = x;
                while x < w && img.get_pixel(x, y)[3] == 0 { x += 1; }
                if x - x0 >= 2 { runs.push((x0, x)); }
            } else {
                x += 1;
            }
        }
        // 与上一行延续中的行带匹配；不匹配的关闭
        let mut next_active: Vec<(u32, u32, u32)> = Vec::new();
        let mut used = vec![false; runs.len()];
        for (x0, x1, y0) in active.drain(..) {
            let mut matched = false;
            for (i, (rx0, rx1)) in runs.iter().enumerate() {
                if !used[i] && *rx0 == x0 && *rx1 == x1 {
                    used[i] = true;
                    next_active.push((x0, x1, y0));
                    matched = true;
                    break;
                }
            }
            if !matched { close(&mut gaps, x0, x1, y0, y); }
        }
        for (i, (rx0, rx1)) in runs.iter().enumerate() {
            if !used[i] { next_active.push((*rx0, *rx1, y)); }
        }
        active = next_active;
    }
    for (x0, x1, y0) in active.drain(..) {
        close(&mut gaps, x0, x1, y0, h);
    }
    gaps.sort_by(|a, b| (a.y, a.x).cmp(&(b.y, b.x)));
    gaps
}

/// 疑似漏滚/未覆盖拼缝带：以拼缝位置为中心取 24px 宽的带状区域（用于 UI 高亮提示）
pub fn seam_gap_band(img_w: u32, img_h: u32, dir: Direction, seam_pos: u32) -> GapRegion {
    let band: u32 = 24;
    match dir {
        Direction::Vertical | Direction::Mixed => {
            let y = seam_pos.saturating_sub(band / 2).min(img_h.saturating_sub(1));
            let hh = band.min(img_h.saturating_sub(y));
            GapRegion { x: 0, y, w: img_w, h: hh, kind: "seam".into() }
        }
        Direction::Horizontal => {
            let x = seam_pos.saturating_sub(band / 2).min(img_w.saturating_sub(1));
            let ww = band.min(img_w.saturating_sub(x));
            GapRegion { x, y: 0, w: ww, h: img_h, kind: "seam".into() }
        }
    }
}

/// 全向缺口补齐：透明像素先向左/上邻取色，再从右/下邻回填；仍无邻可取的填深灰底。
pub fn fill_gaps(img: &mut RgbaImage, max_gap: u32) {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 { return; }
    // 正向：左邻优先，其次上邻
    for y in 0..h {
        for x in 0..w {
            if img.get_pixel(x, y)[3] == 0 {
                let mut src: Option<Rgba<u8>> = None;
                if x > 0 {
                    let p = *img.get_pixel(x - 1, y);
                    if p[3] > 0 { src = Some(p); }
                }
                if src.is_none() && y > 0 {
                    let p = *img.get_pixel(x, y - 1);
                    if p[3] > 0 { src = Some(p); }
                }
                if let Some(p) = src { img.put_pixel(x, y, p); }
            }
        }
    }
    // 反向：右邻优先，其次下邻（覆盖左上角/整行边界等情况）
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            if img.get_pixel(x, y)[3] == 0 {
                let mut src: Option<Rgba<u8>> = None;
                if x + 1 < w {
                    let p = *img.get_pixel(x + 1, y);
                    if p[3] > 0 { src = Some(p); }
                }
                if src.is_none() && y + 1 < h {
                    let p = *img.get_pixel(x, y + 1);
                    if p[3] > 0 { src = Some(p); }
                }
                if let Some(p) = src { img.put_pixel(x, y, p); }
            }
        }
    }
    // 兜底：整块全透明的极端图填深灰，避免成图带透明洞
    for p in img.pixels_mut() {
        if p[3] == 0 { *p = Rgba([24, 28, 38, 255]); }
    }
    let _ = max_gap;
}

/// 拼接输入图缓存（按路径列表命中），手动微调时避免反复解码 PNG
static CACHE: OnceLock<Mutex<Option<(Vec<String>, Arc<Vec<RgbaImage>>)>>> = OnceLock::new();

fn load_images_cached(paths: &[String]) -> Result<Arc<Vec<RgbaImage>>, String> {
    let cell = CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = cell.lock().map_err(|_| "拼接缓存锁失败".to_string())?;
    if let Some((cached_paths, imgs)) = guard.as_ref() {
        if cached_paths == paths {
            return Ok(imgs.clone());
        }
    }
    let mut imgs = Vec::with_capacity(paths.len());
    for p in paths {
        let img = image::open(p)
            .map_err(|e| format!("读取 {} 失败: {}", p, e))?
            .to_rgba8();
        imgs.push(img);
    }
    let arc = Arc::new(imgs);
    *guard = Some((paths.to_vec(), arc.clone()));
    Ok(arc)
}

/// Tauri 命令：把磁盘上连续抓取的截图拼接成一张长图，保存并返回 data URL 供预览。
/// - `direction`: "vertical"（默认，向下滚动）/ "horizontal"（向右滚动）
/// - `adjusts`: 可选，逐拼缝手动微调增量（第 i 项作用于第 i 处拼缝的重叠像素，单位 1px，正=加大重叠）
/// - `save`: 可选，默认 true 落盘；手动 1px 微调预览时传 false，避免每次按键都产生中间文件
/// - `directions`: 可选，逐段滚动方向（up/down/left/right，长度=帧数-1）；传了就走二维拼接
///   （支持中途换向，如向下接完暂停再向左，成品 L 形、空白白底），不传走原单方向拼接
/// 返回 seams（每处拼缝自动/实际重叠与坐标）与 gaps（透明缺口 + 疑似漏滚拼缝带），供 UI 高亮与手动补。
#[tauri::command]
pub fn stitch_files(
    paths: Vec<String>,
    direction: Option<String>,
    adjusts: Option<Vec<i32>>,
    save: Option<bool>,
    directions: Option<Vec<String>>,
) -> Result<StitchResult, String> {
    if paths.len() < 2 {
        return Err("至少需要 2 张截图才能拼接（请连续抓取多屏）".into());
    }
    let adj = adjusts.unwrap_or_default();
    let imgs = load_images_cached(&paths)?;
    // 有逐段方向 → 二维拼接（中途换向）；否则原单方向管线不变
    let scroll_dirs: Vec<ScrollDir> = match &directions {
        Some(list) if !list.is_empty() => list
            .iter()
            .map(|s| ScrollDir::parse(s))
            .collect::<Result<Vec<_>, _>>()?,
        _ => Vec::new(),
    };
    let is_2d = !scroll_dirs.is_empty();
    let (raw, seams, dir) = if is_2d {
        let (img, seams) = stitch_2d(&imgs, &scroll_dirs, &adj, 0.92)?;
        let all_v = scroll_dirs.iter().all(|d| d.is_vertical());
        let all_h = scroll_dirs.iter().all(|d| !d.is_vertical());
        let dir = if all_v {
            Direction::Vertical
        } else if all_h {
            Direction::Horizontal
        } else {
            Direction::Mixed
        };
        (img, seams, dir)
    } else {
        let dir = Direction::parse(direction.as_deref())?;
        let (img, seams) = stitch_with_adjust(&imgs, 0.92, dir, &adj)?;
        (img, seams, dir)
    };

    // 1) 透明未覆盖区（在补底前扫描）
    let mut gaps = detect_transparent_gaps(&raw);
    // 2) 自动匹配不可靠的拼缝：输出高亮带，提示用户用方向键手动 1px 微调
    for s in &seams {
        if s.suspect {
            let band = if is_2d {
                // 二维：高亮带只盖该拼缝的重叠矩形（至少 8px 厚便于看见）
                let (bw, bh) = if s.axis == "horizontal" {
                    (s.seam_w.max(8), s.seam_h)
                } else {
                    (s.seam_w, s.seam_h.max(8))
                };
                GapRegion { x: s.seam_x, y: s.seam_y, w: bw, h: bh, kind: "seam".into() }
            } else {
                seam_gap_band(raw.width(), raw.height(), dir, s.pos)
            };
            if band.w > 0 && band.h > 0 { gaps.push(band); }
        }
    }

    // 3) 全向缺口补齐后保存成品（二维拼接已白底填充，跳过邻色涂抹）
    let mut out = raw;
    if !is_2d {
        fill_gaps(&mut out, 64);
    }

    let mut saved_path = String::new();
    if save.unwrap_or(true) {
        let path = crate::app_info::capture_dir()
            .join(format!("long_{}.png", chrono::Local::now().format("%Y%m%d_%H%M%S_%3f")));
        out.save(&path).map_err(|e| format!("保存长图失败: {}", e))?;
        saved_path = path.to_string_lossy().to_string();
    }
    let mut buf = Cursor::new(Vec::new());
    out.write_to(&mut buf, image::ImageFormat::Png)
        .map_err(|e| format!("PNG 编码失败: {}", e))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(buf.into_inner());
    let overlaps: Vec<u32> = seams.iter().map(|s| s.overlap).collect();
    Ok(StitchResult {
        data_url: format!("data:image/png;base64,{}", b64),
        saved_path,
        width: out.width(),
        height: out.height(),
        screens: paths.len(),
        overlaps,
        direction: dir,
        seams,
        gaps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{imageops::crop_imm, Rgba};
    use std::fs;

    fn solid(w: u32, h: u32, color: [u8; 4]) -> RgbaImage {
        RgbaImage::from_fn(w, h, |_, _| Rgba(color))
    }

    /// 确定性伪随机纹理（确保每行/每列几乎唯一，模拟真实网页内容）
    fn tex(w: u32, h: u32, seed: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            let mut v = seed
                .wrapping_mul(2654435761)
                .wrapping_add(y.wrapping_mul(40503))
                .wrapping_add(x.wrapping_mul(12289));
            v ^= v >> 13;
            v = v.wrapping_mul(1274126177);
            v ^= v >> 16;
            Rgba([(v & 0xff) as u8, ((v >> 8) & 0xff) as u8, ((v >> 16) & 0xff) as u8, 255])
        })
    }

    #[test]
    fn test_vertical_stitch_with_overlap() {
        let mut a = solid(100, 100, [255, 255, 255, 255]);
        let mut b = solid(100, 100, [255, 255, 255, 255]);
        for y in 0..70 {
            for x in 0..100 {
                a.put_pixel(x, y, Rgba([0, 0, 0, 255]));
                b.put_pixel(x, y + 30, Rgba([0, 0, 0, 255]));
            }
        }
        let out = stitch_vertical(&[a, b], 0.9).unwrap();
        assert!(out.height() >= 170, "拼接后高度应约 170，实际 {}", out.height());
    }

    #[test]
    fn test_no_images() {
        assert!(stitch_vertical(&[], 0.9).is_err());
        let r = stitch_files(vec![], None, None, None, None);
        assert!(r.is_err());
    }

    #[test]
    fn test_single_image() {
        let img = solid(10, 10, [1, 2, 3, 255]);
        let out = stitch_vertical(&[img], 0.9).unwrap();
        assert_eq!(out.width(), 10);
        assert_eq!(out.height(), 10);
    }

    /// 20 组离线测试：不同宽度/高度/重叠量的滚动截屏，拼接缝错位 ≤2px
    #[test]
    fn test_20_scroll_cases_seam_within_2px() {
        let mut passed = 0;
        for i in 0..20u32 {
            let w = 80 + (i % 3) * 24;
            let h = 90 + i * 3;
            let overlap = 10 + (i % 5) * 9; // 10..46
            let big = tex(w, h * 2, 1000 + i);
            let a = crop_imm(&big, 0, 0, w, h).to_image();
            let b = crop_imm(&big, 0, h - overlap, w, h).to_image();
            let (out, ovs) = stitch_vertical_detail(&[a, b], 0.92).unwrap();
            let expected = (h * 2 - overlap) as i64;
            let diff = (out.height() as i64 - expected).abs();
            assert!(diff <= 2, "case {}: 期望高 {} 实际 {} (检测重叠 {:?})", i, expected, out.height(), ovs);
            // 拼缝处内容应与原图逐行一致：抽样检查拼缝附近一行
            let seam_y = h - overlap / 2;
            for x in (0..w).step_by(7) {
                assert_eq!(out.get_pixel(x, seam_y), big.get_pixel(x, seam_y), "case {} 拼缝像素错位", i);
            }
            passed += 1;
        }
        assert_eq!(passed, 20);
    }

    /// 20 组离线测试（横向）：不同高度/宽度/重叠量的左右滚动截屏，拼缝错位 ≤2px
    #[test]
    fn test_horizontal_stitch_20_cases() {
        let mut passed = 0;
        for i in 0..20u32 {
            let h = 80 + (i % 4) * 22;
            let w = 100 + i * 3;
            let overlap = 10 + (i % 5) * 11; // 10..54
            let big = tex(w * 2, h, 3000 + i);
            let a = crop_imm(&big, 0, 0, w, h).to_image();
            let b = crop_imm(&big, w - overlap, 0, w, h).to_image();
            let (out, seams) = stitch_with_adjust(&[a, b], 0.92, Direction::Horizontal, &[]).unwrap();
            let expected = (w * 2 - overlap) as i64;
            let diff = (out.width() as i64 - expected).abs();
            assert!(diff <= 2, "横向 case {}: 期望宽 {} 实际 {} (检测重叠 {:?})", i, expected, out.width(), seams);
            assert_eq!(out.height(), h);
            // 拼缝处像素应与原图逐列一致
            let seam_x = w - overlap / 2;
            for y in (0..h).step_by(7) {
                assert_eq!(out.get_pixel(seam_x, y), big.get_pixel(seam_x, y), "横向 case {} 拼缝像素错位", i);
            }
            passed += 1;
        }
        assert_eq!(passed, 20);
    }

    /// 手动 1px 微调：逐拼缝 ±1px 改变重叠与成品尺寸，内容对齐关系正确，越界钳制
    #[test]
    fn test_manual_adjust_1px() {
        let w = 90u32;
        let big = tex(w, 300, 42);
        let a = crop_imm(&big, 0, 0, w, 140).to_image();
        let b = crop_imm(&big, 0, 100, w, 140).to_image(); // 与 a 重叠 40px

        // 基线：自动重叠 40 → 高 240，内容逐行等于 big 0..240
        let (base, seams) = stitch_with_adjust(&[a.clone(), b.clone()], 0.92, Direction::Vertical, &[]).unwrap();
        assert_eq!(seams[0].auto_overlap, 40, "自动重叠应 40，实际 {}", seams[0].auto_overlap);
        assert_eq!(seams.len(), 1);
        assert_eq!(seams[0].pos, 100);
        assert_eq!(base.height(), 240);

        // +1px 微调（重叠 41 → 高 239）：拼缝处少 1 行重复内容
        let (plus, sp) = stitch_with_adjust(&[a.clone(), b.clone()], 0.92, Direction::Vertical, &[1]).unwrap();
        assert_eq!(sp[0].overlap, 41);
        assert_eq!(plus.height(), 239);
        // +1 后 b 起点从 y=100 上移到 y=99：第 99 行起等于 big 的 100..239 行（跳过 1 行）
        for y in [0u32, 98] {
            assert_eq!(plus.get_pixel(10, y), big.get_pixel(10, y), "+1 后第 {} 行应等于原图", y);
        }
        for y in [99u32, 100, 150, 238] {
            assert_eq!(plus.get_pixel(10, y), big.get_pixel(10, y + 1), "+1 后第 {} 行应等于原图第 {} 行", y, y + 1);
        }

        // -1px 微调（重叠 39 → 高 241）：拼缝处重复 1 行（b 第 0 行=big 100 行被贴到 y=101）
        let (minus, sm) = stitch_with_adjust(&[a.clone(), b.clone()], 0.92, Direction::Vertical, &[-1]).unwrap();
        assert_eq!(sm[0].overlap, 39);
        assert_eq!(minus.height(), 241);
        assert_eq!(minus.get_pixel(10, 100), big.get_pixel(10, 100));
        assert_eq!(minus.get_pixel(10, 101), big.get_pixel(10, 100), "-1 后第 101 行应重复原图第 100 行");
        assert_eq!(minus.get_pixel(10, 102), big.get_pixel(10, 101));

        // 连续多次 1px：从 40 调到 45 → 高 235，内容仍与 big 对齐
        let (multi, sm5) = stitch_with_adjust(&[a.clone(), b.clone()], 0.92, Direction::Vertical, &[5]).unwrap();
        assert_eq!(sm5[0].overlap, 45);
        assert_eq!(multi.height(), 235);
        assert_eq!(multi.get_pixel(10, 234), big.get_pixel(10, 239), "+5 后末行应为原图第 239 行");

        // 越界钳制：-999 → 重叠 0（高 280）；+999 → 重叠 139（至少保留 1 行新内容，高 141）
        let (lo, sl) = stitch_with_adjust(&[a.clone(), b.clone()], 0.92, Direction::Vertical, &[-999]).unwrap();
        assert_eq!(sl[0].overlap, 0);
        assert_eq!(lo.height(), 280);
        let (hi, sh) = stitch_with_adjust(&[a, b], 0.92, Direction::Vertical, &[999]).unwrap();
        assert_eq!(sh[0].overlap, 139);
        assert_eq!(hi.height(), 141);
    }

    /// 横向手动 1px 微调
    #[test]
    fn test_manual_adjust_horizontal() {
        let h = 70u32;
        let big = tex(300, h, 55);
        let a = crop_imm(&big, 0, 0, 140, h).to_image();
        let b = crop_imm(&big, 100, 0, 140, h).to_image(); // 重叠 40
        let (out, seams) = stitch_with_adjust(&[a.clone(), b.clone()], 0.92, Direction::Horizontal, &[-2]).unwrap();
        assert_eq!(seams[0].auto_overlap, 40);
        assert_eq!(seams[0].overlap, 38);
        assert_eq!(seams[0].pos, 102);
        assert_eq!(out.width(), 242);
        assert_eq!(out.height(), h);
        for x in [0u32, 101, 102, 103, 241] {
            let k = if x <= 101 { x } else { x - 2 };
            assert_eq!(out.get_pixel(x, 5), big.get_pixel(k, 5), "横向 -2 后第 {} 列应等于原图第 {} 列", x, k);
        }
    }

    /// 缺口检测：透明未覆盖区扫描 + 全向补底；疑似拼缝带输出
    #[test]
    fn test_gap_detection_and_fill() {
        // 不等宽两图、内容完全无关（自动重叠 0 → suspect）：
        // a 120x100，b 80x100 → 右侧 40 列在 y=100..200 为透明未覆盖区
        let a = solid(120, 100, [10, 20, 30, 255]);
        let b = tex(80, 100, 9);
        let (raw, seams) = stitch_with_adjust(&[a, b], 0.92, Direction::Vertical, &[]).unwrap();
        assert_eq!(seams[0].auto_overlap, 0, "无关图不应误检出重叠");
        assert_eq!(seams[0].overlap, 0);
        assert!(seams[0].suspect, "0 重叠应标记 suspect");
        assert_eq!(raw.height(), 200);

        let gaps = detect_transparent_gaps(&raw);
        assert_eq!(gaps.len(), 1, "应检测到 1 块透明缺口，实际 {:?}", gaps);
        let g = &gaps[0];
        assert_eq!((g.x, g.y, g.w, g.h, g.kind.as_str()), (80, 100, 40, 100, "transparent"), "缺口矩形不符: {:?}", g);

        // 拼接命令层：seams 附带拼缝高亮带，补底后成品无透明像素
        let band = seam_gap_band(raw.width(), raw.height(), Direction::Vertical, seams[0].pos);
        assert_eq!(band.kind, "seam");
        assert_eq!(band.y, 88, "拼缝带应以拼缝 y=100 为中心（12px 前）: {:?}", band);
        assert_eq!(band.h, 24);
        assert_eq!(band.w, 120);

        let mut filled = raw.clone();
        fill_gaps(&mut filled, 64);
        assert!(filled.pixels().all(|p| p[3] == 255), "补底后不应残留透明像素");
        // 缺口列由左邻（b 的最右列）颜色逐列填充
        let edge = *raw.get_pixel(79, 150);
        assert_eq!(filled.get_pixel(80, 150), &edge, "缺口第一列应由 b 的右缘回填");
        assert_eq!(filled.get_pixel(119, 150), &edge, "缺口最右列应逐列回填");
        // 已有内容不受影响
        assert_eq!(filled.get_pixel(10, 150), raw.get_pixel(10, 150));
    }

    /// fill_gaps 全向：左/上/右/下邻都能回填，整块全透明兜底深灰
    #[test]
    fn test_fill_gaps_all_directions() {
        let mut img = RgbaImage::new(6, 6);
        // 仅中心一个像素不透明，其余透明 → 四向逐圈扩散应全部填上中心色
        img.put_pixel(2, 2, Rgba([200, 10, 10, 255]));
        fill_gaps(&mut img, 64);
        assert!(img.pixels().all(|p| p == &Rgba([200, 10, 10, 255])), "中心色应向四周扩散填满");
        // 全透明图 → 深灰兜底
        let mut blank = RgbaImage::new(4, 4);
        fill_gaps(&mut blank, 64);
        assert!(blank.pixels().all(|p| p == &Rgba([24, 28, 38, 255])));
        // 右侧 3 列透明：应从左邻（而非仅第一列）逐列回填
        let mut side = RgbaImage::from_fn(8, 4, |x, _| if x >= 5 { Rgba([0, 0, 0, 0]) } else { Rgba([x as u8 * 10, 1, 2, 255]) });
        fill_gaps(&mut side, 64);
        for x in 5..8 {
            assert_eq!(side.get_pixel(x, 0), &Rgba([40, 1, 2, 255]), "x={} 应由左邻回填", x);
        }
    }

    /// 3 张连续滚动（两处重叠）与重复网格/空白页兜底：不崩溃、高度合理
    #[test]
    fn test_three_screens_and_degenerate_pages() {
        let w = 120;
        let big = tex(w, 400, 77);
        let (out, ovs) = stitch_vertical_detail(
            &[
                crop_imm(&big, 0, 0, w, 150).to_image(),
                crop_imm(&big, 0, 110, w, 150).to_image(),
                crop_imm(&big, 0, 220, w, 150).to_image(),
            ],
            0.92,
        ).unwrap();
        assert_eq!(out.height(), 370, "三屏应得 400-30，实际 {}，重叠 {:?}", out.height(), ovs);
        assert_eq!(out.width(), w);
        assert_eq!(ovs, vec![40, 40]);
        // 第二处拼缝的坐标：第一处后高 260，起点 = 260-40 = 220
        let (_, seams) = stitch_with_adjust(
            &[
                crop_imm(&big, 0, 0, w, 150).to_image(),
                crop_imm(&big, 0, 110, w, 150).to_image(),
                crop_imm(&big, 0, 220, w, 150).to_image(),
            ],
            0.92, Direction::Vertical, &[],
        ).unwrap();
        assert_eq!(seams[0].pos, 110);
        assert_eq!(seams[1].pos, 220);

        // 重复网格 & 大片空白：允许找不准重叠，但不能崩溃/报错
        let mut grid = RgbaImage::from_fn(w, 120, |x, y| {
            if x % 20 == 0 || y % 20 == 0 { Rgba([200, 200, 200, 255]) } else { Rgba([255, 255, 255, 255]) }
        });
        let grid2 = grid.clone();
        let out2 = stitch_vertical(&[grid.clone(), grid2], 0.92).unwrap();
        assert!(out2.height() >= 120);
        let blank = solid(w, 120, [255, 255, 255, 255]);
        let out3 = stitch_vertical(&[blank.clone(), blank.clone(), blank], 0.92).unwrap();
        assert!(out3.height() >= 120);
        grid.put_pixel(0, 0, Rgba([0, 0, 0, 255]));
    }

    /// 重复网格 / 空白页这两个失败用例：标记 suspect → 手动 1px 微调可修正到真实重叠与高度
    #[test]
    fn test_two_failing_cases_recover_by_manual_adjust() {
        // 用例 1：重复网格（20px 周期），真实重叠应为 30px
        let w = 100u32;
        let h = 120u32;
        let big = RgbaImage::from_fn(w, 300, |x, y| {
            if x % 20 == 0 || y % 20 == 0 { Rgba([30, 30, 30, 255]) } else { Rgba([250, 250, 250, 255]) }
        });
        let a = crop_imm(&big, 0, 0, w, h).to_image();
        let b = crop_imm(&big, 0, 90, w, h).to_image(); // 真实重叠 30
        let (_, seams_auto) = stitch_with_adjust(&[a.clone(), b.clone()], 0.92, Direction::Vertical, &[]).unwrap();
        let true_ov = 30i32;
        // 未自动命中真实值：要么 suspect，要么重叠不等于 30；通过手动 1px 调到 30 后内容与高度完全对齐
        let need_delta = true_ov - seams_auto[0].auto_overlap as i32;
        let (fixed, s1) = stitch_with_adjust(&[a.clone(), b.clone()], 0.92, Direction::Vertical, &[need_delta]).unwrap();
        assert_eq!(s1[0].overlap, 30, "手动微调后重叠应为真实 30（自动 {}, 增量 {}，suspect={}）", seams_auto[0].auto_overlap, need_delta, seams_auto[0].suspect);
        assert_eq!(fixed.height(), 210, "修正后高度应为 120+120-30=210");
        for y in [0u32, 89, 90, 120, 209] {
            for x in (0..w).step_by(13) {
                assert_eq!(fixed.get_pixel(x, y), big.get_pixel(x, y), "网格恢复后 ({},{}) 应与原图一致", x, y);
            }
        }

        // 用例 2：大片空白页（几乎全白），真实重叠应为 55px
        let a2 = crop_imm(&big, 0, 0, w, h).to_image();
        let mut b2 = solid(w, h, [255, 255, 255, 255]);
        // b2 顶部 10px 是纯白（与 a2 底部不同），其余贴 big 的 65..185
        let tail = crop_imm(&big, 0, 65, w, h - 10).to_image();
        overlay(&mut b2, &tail, 0, 10);
        let (_, sa2) = stitch_with_adjust(&[a2.clone(), b2.clone()], 0.92, Direction::Vertical, &[]).unwrap();
        let delta2 = 55 - sa2[0].auto_overlap as i32;
        let (fixed2, s2) = stitch_with_adjust(&[a2, b2], 0.92, Direction::Vertical, &[delta2]).unwrap();
        assert_eq!(s2[0].overlap, 55);
        assert_eq!(fixed2.height(), 185);
    }

    /// 中途换向二维拼接（新语义）：向下接完、回顶部向右开新列、再向下，
    /// 右侧列与左侧行对齐拼在右侧，不接在最下方（2026-12-24 费用表真机）
    #[test]
    fn test_stitch_2d_down_right_down_grid() {
        let big = tex(300, 300, 7);
        // 帧 120×100：左列 (0,0)(0,60)(0,120)，回顶向右 (60,0)，右列向下 (60,60)(60,120)
        let frames: Vec<RgbaImage> = [(0u32, 0u32), (0, 60), (0, 120), (60, 0), (60, 60), (60, 120)]
            .iter()
            .map(|&(x, y)| crop_imm(&big, x, y, 120, 100).to_image())
            .collect();
        let dirs = vec![ScrollDir::Down, ScrollDir::Down, ScrollDir::Right, ScrollDir::Down, ScrollDir::Down];
        let (img, seams) = stitch_2d(&frames, &dirs, &[], 0.92).unwrap();
        // 覆盖 x 0..180、y 0..220
        assert_eq!((img.width(), img.height()), (180, 220), "网格画布应 180×220，实际 {}×{}", img.width(), img.height());
        assert_eq!(seams.len(), 5);
        assert_eq!(seams[0].overlap, 40, "向下步 60、帧高 100，重叠应 40");
        assert_eq!(seams[2].overlap, 60, "向右步 60、帧宽 120，重叠应 60");
        assert_eq!(seams[2].axis, "horizontal");
        // 全图与原内容逐像素一致（右侧列行对齐、无空白段）
        for y in (0..220).step_by(7) {
            for x in (0..180).step_by(7) {
                assert_eq!(img.get_pixel(x, y), big.get_pixel(x, y), "({},{}) 应与原图一致", x, y);
            }
        }
        // 方向段数对不上应报错
        assert!(stitch_2d(&frames, &dirs[..2], &[], 0.92).is_err());
    }

    /// 冻结标题/表头去重：每屏顶部 30px 固定带只保留第一屏的，
    /// 向下拼与 L 形（向下→回顶向右→向下）表头都只出现一次、数据行连续
    #[test]
    fn test_frozen_header_dedup() {
        // 内容 240×300，帧 120×100 = 顶部冻结带 30 + 数据区 70
        let big = tex(240, 300, 11);
        let header = crop_imm(&big, 0, 0, 120, 30).to_image();
        let header_r = crop_imm(&big, 60, 0, 120, 30).to_image();
        let mk = |hdr: &RgbaImage, x: u32, y: u32| {
            let mut f = RgbaImage::new(120, 100);
            overlay(&mut f, hdr, 0, 0);
            // 数据区取内容 y..y+70（y 从 30 起，第一帧数据即表头下方）
            overlay(&mut f, &crop_imm(&big, x, y, 120, 70).to_image(), 0, 30);
            f
        };
        // 左列三屏：数据 y=30/80/130（步 50，数据重叠 20）；右列同理 x=60
        let frames = vec![
            mk(&header, 0, 30), mk(&header, 0, 80), mk(&header, 0, 130),
            mk(&header_r, 60, 30), mk(&header_r, 60, 80), mk(&header_r, 60, 130),
        ];
        // 单向向下：高 = 100 + 50 + 50 = 200，表头只在顶部
        let (v, _) = stitch_with_adjust(&frames[..3], 0.92, Direction::Vertical, &[]).unwrap();
        assert_eq!((v.width(), v.height()), (120, 200), "去重后竖向应 120×200，实际 {}×{}", v.width(), v.height());
        for y in (0..200).step_by(5) {
            for x in (0..120).step_by(5) {
                assert_eq!(v.get_pixel(x, y), big.get_pixel(x, y), "竖向 ({},{}) 应与原图一致", x, y);
            }
        }
        // L 形：宽 180（右列步 60）、高 200，全图与原内容一致
        let dirs = vec![ScrollDir::Down, ScrollDir::Down, ScrollDir::Right, ScrollDir::Down, ScrollDir::Down];
        let (img, _) = stitch_2d(&frames, &dirs, &[], 0.92).unwrap();
        assert_eq!((img.width(), img.height()), (180, 200), "L 形应 180×200，实际 {}×{}", img.width(), img.height());
        for y in (0..200).step_by(5) {
            for x in (0..180).step_by(5) {
                assert_eq!(img.get_pixel(x, y), big.get_pixel(x, y), "L 形 ({},{}) 应与原图一致", x, y);
            }
        }
    }


    /// 右→下（回最左开新行）与右→下原地拐弯（沿右列向下）都要对：
    /// 冻结标题表头只出现一次、无重复行、右列不截断。
    /// 2026-12-24 真机：先向右再向下，表头重复、行重复、Account 列只剩 6/540。
    #[test]
    fn test_stitch_2d_right_down_both_ways() {
        let big = tex(240, 300, 13);
        let header = crop_imm(&big, 0, 0, 120, 30).to_image();
        let header_r = crop_imm(&big, 60, 0, 120, 30).to_image();
        let mk = |hdr: &RgbaImage, x: u32, y: u32| {
            let mut f = RgbaImage::new(120, 100);
            overlay(&mut f, hdr, 0, 0);
            overlay(&mut f, &crop_imm(&big, x, y, 120, 70).to_image(), 0, 30);
            f
        };
        // ①先向右（顶行两帧 x=0/60），回最左再向下（左列 y=80/130）
        let frames = vec![
            mk(&header, 0, 30), mk(&header_r, 60, 30),
            mk(&header, 0, 80), mk(&header, 0, 130),
        ];
        let dirs = vec![ScrollDir::Right, ScrollDir::Down, ScrollDir::Down];
        let (img, _) = stitch_2d(&frames, &dirs, &[], 0.92).unwrap();
        assert_eq!((img.width(), img.height()), (180, 200), "右→下回左应 180×200，实际 {}×{}", img.width(), img.height());
        for y in (0..200).step_by(5) {
            for x in (0..120).step_by(5) {
                assert_eq!(img.get_pixel(x, y), big.get_pixel(x, y), "回左 ({},{}) 应与原图一致", x, y);
            }
        }
        for y in (0..100).step_by(5) {
            for x in (120..180).step_by(5) {
                assert_eq!(img.get_pixel(x, y), big.get_pixel(x, y), "顶行右段 ({},{}) 应与原图一致", x, y);
            }
        }
        // ②先向右，不回位原地拐弯沿右列向下（右列 y=80/130）
        let frames2 = vec![
            mk(&header, 0, 30), mk(&header_r, 60, 30),
            mk(&header_r, 60, 80), mk(&header_r, 60, 130),
        ];
        let (img2, _) = stitch_2d(&frames2, &dirs, &[], 0.92).unwrap();
        assert_eq!((img2.width(), img2.height()), (180, 200), "右→下拐弯应 180×200，实际 {}×{}", img2.width(), img2.height());
        for y in (0..200).step_by(5) {
            for x in (60..180).step_by(5) {
                assert_eq!(img2.get_pixel(x, y), big.get_pixel(x, y), "右列 ({},{}) 应与原图一致（不截断不重复）", x, y);
            }
        }
    }

    /// 表格周期网格：每 25px 一条网格线、行内大片白底，单行探针会误匹配；
    /// 整带匹配步进必须精确，无重复行。
    #[test]
    fn test_periodic_grid_no_duplicate_rows() {
        let mut big = tex(160, 400, 17);
        for y in 0..400u32 {
            for x in 0..160u32 {
                if y % 25 == 0 || x % 40 == 0 {
                    big.put_pixel(x, y, Rgba([200, 200, 200, 255]));
                } else if (x * 7 + y * 13) % 11 != 0 {
                    big.put_pixel(x, y, Rgba([255, 255, 255, 255]));
                }
            }
        }
        // 帧高 100、步 50（重叠 50，正好两个网格周期）
        let frames: Vec<RgbaImage> = [0u32, 50, 100, 150]
            .iter().map(|&y| crop_imm(&big, 0, y, 160, 100).to_image()).collect();
        let (img, seams) = stitch_with_adjust(&frames, 0.92, Direction::Vertical, &[]).unwrap();
        assert_eq!(img.height(), 250, "步 50×3+100=250，实际 {}", img.height());
        assert!(seams.iter().all(|s| s.overlap == 50), "每缝重叠应 50: {:?}", seams.iter().map(|s| s.overlap).collect::<Vec<_>>());
        for y in (0..250).step_by(3) {
            for x in (0..160).step_by(7) {
                assert_eq!(img.get_pixel(x, y), big.get_pixel(x, y), "({},{}) 应与原图一致", x, y);
            }
        }
    }

    /// stitch_files 真实读盘、横向/竖向拼接、缺口高亮输出并落盘 PNG
    #[test]
    fn test_stitch_files_writes_png() {
        let dir = std::env::temp_dir().join("annotator_stitch_test");
        let _ = fs::create_dir_all(&dir);

        // 竖向
        let big = tex(100, 200, 5);
        let p1 = dir.join("s1.png");
        let p2 = dir.join("s2.png");
        crop_imm(&big, 0, 0, 100, 120).to_image().save(&p1).unwrap();
        crop_imm(&big, 0, 80, 100, 120).to_image().save(&p2).unwrap();
        let paths = vec![p1.to_string_lossy().to_string(), p2.to_string_lossy().to_string()];
        let r = stitch_files(paths.clone(), None, None, None, None).unwrap();
        assert_eq!(r.height, 200, "s1 覆盖 0..120，s2 覆盖 80..200，重叠 40，总高应为 200，实际 {}", r.height);
        assert_eq!(r.screens, 2);
        assert_eq!(r.overlaps, vec![40]);
        assert_eq!(r.direction, Direction::Vertical);
        assert_eq!(r.seams.len(), 1);
        assert_eq!(r.seams[0].auto_overlap, 40);
        assert_eq!(r.seams[0].pos, 80);
        assert!(!r.seams[0].suspect);
        assert!(r.gaps.is_empty(), "无缝图不应有缺口: {:?}", r.gaps);
        assert!(r.data_url.starts_with("data:image/png;base64,"));
        let p = std::path::Path::new(&r.saved_path);
        assert!(p.exists(), "长图应真实写盘: {}", r.saved_path);
        let bytes = fs::read(p).unwrap();
        assert_eq!(&bytes[0..4], &[0x89, b'P', b'N', b'G']);
        let _ = fs::remove_file(p);

        // 手动微调 -2px → 高 202
        let r2 = stitch_files(paths.clone(), None, Some(vec![-2]), None, None).unwrap();
        assert_eq!(r2.height, 202);
        assert_eq!(r2.seams[0].overlap, 38);
        let _ = fs::remove_file(&r2.saved_path);

        // 缓存命中：同一 paths 第二次调用结果稳定
        let r2b = stitch_files(paths.clone(), Some("vertical".into()), Some(vec![-2]), None, None).unwrap();
        assert_eq!(r2b.height, 202);
        let _ = fs::remove_file(&r2b.saved_path);

        // save=false 微调预览：返回 dataUrl 但不写盘（savedPath 为空）
        let r3 = stitch_files(paths.clone(), None, Some(vec![3]), Some(false), None).unwrap();
        assert_eq!(r3.height, 197);
        assert!(r3.saved_path.is_empty(), "save=false 不应落盘: {}", r3.saved_path);
        assert!(r3.data_url.starts_with("data:image/png;base64,"));

        // 横向
        let big_h = tex(240, 80, 6);
        let h1 = dir.join("h1.png");
        let h2 = dir.join("h2.png");
        crop_imm(&big_h, 0, 0, 150, 80).to_image().save(&h1).unwrap();
        crop_imm(&big_h, 110, 0, 130, 80).to_image().save(&h2).unwrap();
        let rh = stitch_files(
            vec![h1.to_string_lossy().to_string(), h2.to_string_lossy().to_string()],
            Some("horizontal".into()),
            None,
            None,
            None,
        ).unwrap();
        assert_eq!(rh.direction, Direction::Horizontal);
        assert_eq!(rh.width, 240, "横向 150+130-40=240，实际 {}", rh.width);
        assert_eq!(rh.height, 80);
        assert_eq!(rh.overlaps, vec![40]);
        let _ = fs::remove_file(&rh.saved_path);

        // 无效方向应报错
        assert!(stitch_files(vec!["a.png".into(), "b.png".into()], Some("diagonal".into()), None, None, None).is_err());
    }
}