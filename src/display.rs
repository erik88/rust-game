//! High-DPI window creation and crisp integer (1x1 -> 2x2) pixel scaling.
//!
//! The game's art is authored at 1x pixel resolution (`SCREEN_WIDTH` x
//! `SCREEN_HEIGHT`, or `VIEW_WIDTH` x `VIEW_HEIGHT` in the level editor). On a
//! high-DPI display we want every 1x1 art pixel to render as a crisp 2x2 block
//! of physical pixels rather than either appearing tiny or being blurred by OS
//! bitmap scaling.
//!
//! Platform backends differ in how they expose HiDPI:
//! - **macOS (`cocoa`) and Linux Wayland (`wayland`)** scale the window's
//!   drawable backing store automatically when `allow_highdpi` is enabled: an
//!   800x600 logical window gets a 1600x1200 physical drawable on a 2x display.
//!   Setting `canvas.set_logical_size(800, 600)` with nearest-neighbor texture
//!   filtering then maps 1x1 logical pixels straight to 2x2 physical pixels.
//! - **Linux X11 (`x11`) and Windows (`windows`, with `permonitorv2` DPI
//!   awareness)** keep `output_size == window.size()`, so an 800x600 window
//!   stays 800x600 physical pixels on a 4K/HiDPI screen. On those backends we
//!   query the display's DPI (and usable bounds) and double the window size to
//!   1600x1200 when the screen is high-DPI and large enough to fit it, while
//!   keeping `canvas.set_logical_size(800, 600)`.
//! - **Unscaled 4K+ displays** (e.g. a 3840x2160 monitor at 100% OS scaling)
//!   also trigger 2x window sizing when the usable bounds are at least
//!   3200x1800, since OS-scaled 4K/5K/6K monitors always report smaller logical
//!   bounds (1920x1080 .. 3008x1692) and are therefore never double-scaled.

use sdl2::VideoSubsystem;
use sdl2::render::WindowCanvas;
use sdl2::video::WindowPos;

/// DPI threshold above which a non-OS-scaled display (X11, Windows) is treated
/// as high-DPI and gets a 2x window. Standard desktop DPI is 96; 144 matches
/// 150% scaling and covers 4K 27" monitors (~163 DPI) and 200% scaling (192).
pub const HIGH_DPI_THRESHOLD: f32 = 144.0;

/// Usable display dimensions at or above which a display is treated as an
/// unscaled 4K+ high-DPI panel even when the backend reports 96 DPI.
const UNSCALED_HIDPI_MIN_WIDTH: u32 = 3200;
const UNSCALED_HIDPI_MIN_HEIGHT: u32 = 1800;

/// Vertical pixels reserved for window decorations (title bar / borders) when
/// checking whether a 2x window fits inside the display's usable bounds.
const WINDOW_CHROME_MARGIN: u32 = 40;

/// Set SDL hints needed for crisp nearest-neighbor pixel scaling and accurate
/// Windows DPI reporting. Must be called before `sdl2::init()`.
pub fn configure_dpi_hints() {
    // Straight 1x1 -> 2x2 nearest-neighbor sampling — never blurry bilinear.
    sdl2::hint::set("SDL_RENDER_SCALE_QUALITY", "0");
    // Opt into per-monitor DPI awareness on Windows so the OS does not apply
    // blurry bitmap stretching and `display_dpi` reports the true scaled DPI.
    sdl2::hint::set("SDL_WINDOWS_DPI_AWARENESS", "permonitorv2");
}

/// Window creation parameters decided for a logical `(width, height)` canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowScalePlan {
    /// Integer multiplier applied to the window's logical creation dimensions
    /// (`1` or `2`). On OS-scaled backends (macOS Retina, Wayland 200%) this
    /// stays `1` while `allow_highdpi` supplies the 2x physical backing store.
    pub window_scale: u32,
    /// Whether to pass `SDL_WINDOW_ALLOW_HIGHDPI` to the window builder.
    pub allow_highdpi: bool,
}

/// Decide the window creation scale and HiDPI flag from display metrics.
///
/// `requested_scale` is an optional explicit override (`Some(1)` or `Some(2)`),
/// e.g. from a `--scale` CLI flag. Passing `None` auto-detects high-DPI.
pub fn choose_window_scale(
    logical_w: u32,
    logical_h: u32,
    driver: &str,
    dpi: Option<f32>,
    usable_bounds: Option<(u32, u32)>,
    requested_scale: Option<u32>,
) -> WindowScalePlan {
    if let Some(scale) = requested_scale {
        return match scale {
            1 => WindowScalePlan {
                window_scale: 1,
                allow_highdpi: false,
            },
            _ => WindowScalePlan {
                // On OS-scaled backends we start at 1x with `allow_highdpi` and
                // only double the window if the OS didn't already give us a 2x
                // physical drawable (see `create_window_and_canvas`).
                window_scale: if os_scales_window(driver) { 1 } else { 2 },
                allow_highdpi: true,
            },
        };
    }

    let fits_2x = usable_bounds.is_some_and(|(uw, uh)| {
        uw >= logical_w.saturating_mul(2)
            && uh >= logical_h.saturating_mul(2).saturating_add(WINDOW_CHROME_MARGIN)
    });

    let high_dpi = !os_scales_window(driver) && dpi.is_some_and(|d| d >= HIGH_DPI_THRESHOLD);
    let unscaled_4k = usable_bounds
        .is_some_and(|(uw, uh)| uw >= UNSCALED_HIDPI_MIN_WIDTH && uh >= UNSCALED_HIDPI_MIN_HEIGHT);

    WindowScalePlan {
        window_scale: if fits_2x && (high_dpi || unscaled_4k) {
            2
        } else {
            1
        },
        allow_highdpi: true,
    }
}

/// Whether the SDL video driver natively scales window backing stores on HiDPI
/// displays when `SDL_WINDOW_ALLOW_HIGHDPI` is set.
fn os_scales_window(driver: &str) -> bool {
    matches!(driver, "cocoa" | "wayland")
}

/// Parse a `--scale` argument value (`"1"` or `"2"`).
pub fn parse_scale_arg(val: &str) -> Result<u32, String> {
    match val {
        "1" => Ok(1),
        "2" => Ok(2),
        _ => Err(format!("invalid --scale value '{val}' (expected 1 or 2)")),
    }
}

/// Create an accelerated window and canvas sized for the current display's DPI,
/// with `canvas.set_logical_size(logical_w, logical_h)` configured so all game
/// and UI rendering stays in 1x logical pixel coordinates and scales crisply
/// 1x1 -> 2x2 on high-DPI displays.
pub fn create_window_and_canvas(
    video: &VideoSubsystem,
    title: &str,
    logical_w: u32,
    logical_h: u32,
    vsync: bool,
    requested_scale: Option<u32>,
) -> Result<WindowCanvas, String> {
    let driver = video.current_video_driver();
    let dpi = video
        .display_dpi(0)
        .ok()
        .map(|(ddpi, hdpi, vdpi)| ddpi.max(hdpi).max(vdpi));
    let usable_bounds = video
        .display_usable_bounds(0)
        .ok()
        .map(|r| (r.width(), r.height()));

    let plan = choose_window_scale(
        logical_w,
        logical_h,
        driver,
        dpi,
        usable_bounds,
        requested_scale,
    );

    let mut window_builder = video.window(
        title,
        logical_w * plan.window_scale,
        logical_h * plan.window_scale,
    );
    window_builder.position_centered();
    if plan.allow_highdpi {
        window_builder.allow_highdpi();
    }
    let window = window_builder.build().map_err(|e| e.to_string())?;

    let mut canvas_builder = window.into_canvas().accelerated();
    if vsync {
        canvas_builder = canvas_builder.present_vsync();
    }
    let mut canvas = canvas_builder.build().map_err(|e| e.to_string())?;

    // If the user explicitly asked for `--scale 2` on an OS-scaled backend
    // (macOS/Wayland) whose display is 1x (not Retina/HiDPI), double the window
    // now so they still get a 2x window instead of staying at 1x.
    if requested_scale == Some(2)
        && plan.window_scale == 1
        && let Ok((out_w, out_h)) = canvas.output_size()
        && (out_w < logical_w * 2 || out_h < logical_h * 2)
    {
        let window = canvas.window_mut();
        let _ = window.set_size(logical_w * 2, logical_h * 2);
        window.set_position(WindowPos::Centered, WindowPos::Centered);
    }

    canvas
        .set_logical_size(logical_w, logical_h)
        .map_err(|e| e.to_string())?;

    Ok(canvas)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_1080p_stays_1x_on_all_drivers() {
        for driver in ["x11", "wayland", "windows", "cocoa"] {
            let plan = choose_window_scale(800, 600, driver, Some(96.0), Some((1920, 1040)), None);
            assert_eq!(plan.window_scale, 1, "driver={driver}");
            assert!(plan.allow_highdpi, "driver={driver}");
        }
    }

    #[test]
    fn x11_and_windows_double_window_on_high_dpi_when_it_fits() {
        for driver in ["x11", "windows"] {
            let plan = choose_window_scale(800, 600, driver, Some(192.0), Some((3840, 2100)), None);
            assert_eq!(plan.window_scale, 2, "driver={driver}");

            // 150% DPI (144) on a 2560x1600 laptop also scales to 2x.
            let plan_150 =
                choose_window_scale(800, 600, driver, Some(144.0), Some((2560, 1540)), None);
            assert_eq!(plan_150.window_scale, 2, "driver={driver}");
        }
    }

    #[test]
    fn high_dpi_1080p_laptop_does_not_overflow_screen() {
        // 1920x1040 usable height cannot fit 1200px + window chrome, so stay 1x.
        let plan = choose_window_scale(800, 600, "windows", Some(144.0), Some((1920, 1040)), None);
        assert_eq!(plan.window_scale, 1);
    }

    #[test]
    fn os_scaled_backends_do_not_double_window_on_retina_or_wayland_2x() {
        // On Wayland/macOS at 200% scaling, logical usable bounds are half the
        // physical panel size and allow_highdpi supplies the 2x drawable.
        let wayland_4k_2x =
            choose_window_scale(800, 600, "wayland", Some(192.0), Some((1920, 1040)), None);
        assert_eq!(wayland_4k_2x.window_scale, 1);
        assert!(wayland_4k_2x.allow_highdpi);

        let macos_5k_2x =
            choose_window_scale(800, 600, "cocoa", Some(144.0), Some((2560, 1400)), None);
        assert_eq!(macos_5k_2x.window_scale, 1);
        assert!(macos_5k_2x.allow_highdpi);
    }

    #[test]
    fn unscaled_4k_monitor_scales_to_2x_even_at_96_dpi() {
        // 3840x2100 usable bounds means unscaled 4K on any driver.
        for driver in ["x11", "wayland", "windows"] {
            let plan = choose_window_scale(800, 600, driver, Some(96.0), Some((3840, 2100)), None);
            assert_eq!(plan.window_scale, 2, "driver={driver}");
        }
    }

    #[test]
    fn explicit_scale_override_is_respected() {
        let forced_1x =
            choose_window_scale(800, 600, "x11", Some(192.0), Some((3840, 2100)), Some(1));
        assert_eq!(
            forced_1x,
            WindowScalePlan {
                window_scale: 1,
                allow_highdpi: false,
            }
        );

        let forced_2x_x11 =
            choose_window_scale(800, 600, "x11", Some(96.0), Some((1920, 1040)), Some(2));
        assert_eq!(
            forced_2x_x11,
            WindowScalePlan {
                window_scale: 2,
                allow_highdpi: true,
            }
        );

        // On Wayland/Cocoa, --scale 2 keeps initial window_scale = 1 and lets
        // create_window_and_canvas double only if the OS drawable is 1x.
        let forced_2x_wayland =
            choose_window_scale(800, 600, "wayland", Some(96.0), Some((1920, 1040)), Some(2));
        assert_eq!(
            forced_2x_wayland,
            WindowScalePlan {
                window_scale: 1,
                allow_highdpi: true,
            }
        );
    }

    #[test]
    fn parse_scale_arg_accepts_1_and_2_only() {
        assert_eq!(parse_scale_arg("1"), Ok(1));
        assert_eq!(parse_scale_arg("2"), Ok(2));
        assert!(parse_scale_arg("0").is_err());
        assert!(parse_scale_arg("3").is_err());
        assert!(parse_scale_arg("auto").is_err());
    }
}
