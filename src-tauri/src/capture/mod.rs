pub mod screen;
pub mod longshot;
pub mod overlay;
pub mod autoscroll;

pub use screen::{
    capture_full, capture_full_base64, capture_region, capture_region_base64,
    copy_image_to_clipboard, grab_region_base64, list_monitors, files_same, read_image_base64,
    save_canvas_png, read_thumb_base64, CaptureResult, MonitorInfo, RegionShot,
};
pub use longshot::{stitch_files, StitchResult};
pub use overlay::{
    close_overlay, crop_frozen, open_overlay, overlay_payload, overlay_ready, overlay_status,
    OverlayState,
};
pub use autoscroll::{auto_scroll_step, ScrollStepResult};
