//! High-resolution / HiDPI window creation and crisp integer (1x1 -> 2x2) pixel scaling.
//!
//! The game's art is authored at 1x pixel resolution (`SCREEN_WIDTH` x
//! `SCREEN_HEIGHT`, or `VIEW_WIDTH` x `VIEW_HEIGHT` in the level editor). On
//! high-resolution displays (e.g. 2560x1440, 2880x1800, 3840x2160) or HiDPI
//! screens we want every 1x1 art pixel to render as a crisp 2x2 block of
//! physical pixels with nearest-neighbor sampling (no blurring or aliasing).
//!
//! Platform backends differ in how they expose HiDPI:
//! - **macOS (`cocoa`) and Linux Wayland (`wayland`)** scale the window's
//!   drawable backing store automatically when `allow_highdpi` is enabled and
//!   OS display scaling is active (e.g. macOS 2x Retina or Wayland 200%): an
//!   800x600 logical window already gets a 1600x1200 physical drawable. On
//!   those backends we start at 1x with `allow_highdpi`, then check
//!   `canvas.output_size()`: if the OS did not already give us a 2x backing
//!   store (for instance on an unscaled 2880x1800, 2560x1440, or 4K display)
//!   and a 2x window fits inside the usable bounds, we resize the window to 2x.
//! - **Linux X11 (`x11`) and Windows (`windows`, with `permonitorv2` DPI
//!   awareness)** keep `output_size == window.size()`, so we create a 2x
//!   window directly whenever it fits inside the display's usable bounds.
//!
//! In all cases `canvas.set_logical_size(logical_w, logical_h)` with
//! `SDL_RENDER_SCALE_QUALITY=0` and `ScaleMode::Nearest` keeps all game/UI
//! coordinates at 1x and maps every logical pixel to an exact 2x2 block.

use sdl2::VideoSubsystem;
use sdl2::render::WindowCanvas;
use sdl2::video::WindowPos;

/// Vertical pixels reserved for window decorations (title bar / borders) when
/// checking whether a 2x window fits inside the display's usable bounds.
const WINDOW_CHROME_MARGIN: u32 = 40;

/// Set SDL hints needed for crisp nearest-neighbor pixel scaling and accurate
/// Windows DPI reporting. Must be called before `sdl2::init()`.
pub fn configure_dpi_hints() {
    // Straight 1x1 -> 2x2 nearest-neighbor sampling — never blurry bilinear.
    sdl2::hint::set("SDL_RENDER_SCALE_QUALITY", "0");
    // Opt into per-monitor DPI awareness on Windows so the OS does not apply
    // blurry bitmap stretching and usable bounds reflect physical pixels.
    sdl2::hint::set("SDL_WINDOWS_DPI_AWARENESS", "permonitorv2");
}

/// Window creation parameters decided for a logical `(width, height)` canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowScalePlan {
    /// Integer multiplier applied to the window's logical creation dimensions
    /// (`1` or `2`). On OS-scaled backends (macOS Retina, Wayland) this starts
    /// at `1` so `allow_highdpi` can supply a 2x physical backing store without
    /// accidentally double-scaling to 4x.
    pub window_scale: u32,
    /// Whether to pass `SDL_WINDOW_ALLOW_HIGHDPI` to the window builder.
    pub allow_highdpi: bool,
    /// When `window_scale == 1`, whether to resize the window to 2x after
    /// creation if `canvas.output_size()` is still below 2x (i.e. the OS did
    /// not supply a 2x HiDPI backing store).
    pub upgrade_to_2x_if_unscaled: bool,
}

/// Decide the window creation scale and HiDPI flags from display metrics.
///
/// `requested_scale` is an optional explicit override (`Some(1)` or `Some(2)`),
/// e.g. from a `--scale` CLI flag. Passing `None` automatically scales to 2x
/// whenever a 2x window fits on the display (or via OS HiDPI backing store).
pub fn choose_window_scale(
    logical_w: u32,
    logical_h: u32,
    driver: &str,
    usable_bounds: Option<(u32, u32)>,
    requested_scale: Option<u32>,
) -> WindowScalePlan {
    if let Some(scale) = requested_scale {
        return match scale {
            1 => WindowScalePlan {
                window_scale: 1,
                allow_highdpi: false,
                upgrade_to_2x_if_unscaled: false,
            },
            _ => {
                if os_scales_window(driver) {
                    WindowScalePlan {
                        window_scale: 1,
                        allow_highdpi: true,
                        upgrade_to_2x_if_unscaled: true,
                    }
                } else {
                    WindowScalePlan {
                        window_scale: 2,
                        allow_highdpi: true,
                        upgrade_to_2x_if_unscaled: false,
                    }
                }
            }
        };
    }

    let fits_2x = usable_bounds.is_some_and(|(uw, uh)| {
        uw >= logical_w.saturating_mul(2)
            && uh >= logical_h.saturating_mul(2).saturating_add(WINDOW_CHROME_MARGIN)
    });

    if !fits_2x {
        WindowScalePlan {
            window_scale: 1,
            allow_highdpi: true,
            upgrade_to_2x_if_unscaled: false,
        }
    } else if os_scales_window(driver) {
        WindowScalePlan {
            window_scale: 1,
            allow_highdpi: true,
            upgrade_to_2x_if_unscaled: true,
        }
    } else {
        WindowScalePlan {
            window_scale: 2,
            allow_highdpi: true,
            upgrade_to_2x_if_unscaled: false,
        }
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

/// Create an accelerated window and canvas sized for the current display,
/// with `canvas.set_logical_size(logical_w, logical_h)` configured so all game
/// and UI rendering stays in 1x logical pixel coordinates and scales crisply
/// 1x1 -> 2x2 on high-resolution / HiDPI displays.
pub fn create_window_and_canvas(
    video: &VideoSubsystem,
    title: &str,
    logical_w: u32,
    logical_h: u32,
    vsync: bool,
    requested_scale: Option<u32>,
) -> Result<WindowCanvas, String> {
    let driver = video.current_video_driver();
    let usable_bounds = video
        .display_usable_bounds(0)
        .or_else(|_| video.display_bounds(0))
        .ok()
        .map(|r| (r.width(), r.height()));

    let plan = choose_window_scale(logical_w, logical_h, driver, usable_bounds, requested_scale);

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

    // On OS-scaled backends (Wayland/macOS) we started at 1x with
    // `allow_highdpi` so a 2x Retina/Wayland display isn't doubled to 4x. If
    // the resulting drawable is still below 2x (e.g. an unscaled 2880x1800,
    // 2560x1440, or 4K screen, or an explicit `--scale 2` on a 1x screen),
    // double the window now so we get crisp 1x1 -> 2x2 pixels.
    if plan.upgrade_to_2x_if_unscaled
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
            let plan = choose_window_scale(800, 600, driver, Some((1920, 1040)), None);
            assert_eq!(
                plan,
                WindowScalePlan {
                    window_scale: 1,
                    allow_highdpi: true,
                    upgrade_to_2x_if_unscaled: false,
                },
                "driver={driver}"
            );
        }
    }

    #[test]
    fn high_res_x11_and_windows_double_window_directly() {
        for driver in ["x11", "windows"] {
            for bounds in [(2560, 1400), (2560, 1540), (2880, 1768), (3840, 2100)] {
                let plan = choose_window_scale(800, 600, driver, Some(bounds), None);
                assert_eq!(
                    plan,
                    WindowScalePlan {
                        window_scale: 2,
                        allow_highdpi: true,
                        upgrade_to_2x_if_unscaled: false,
                    },
                    "driver={driver}, bounds={bounds:?}"
                );
            }
        }
    }

    #[test]
    fn high_res_wayland_and_cocoa_upgrade_only_if_os_drawable_is_unscaled() {
        for driver in ["wayland", "cocoa"] {
            for bounds in [(2560, 1400), (2880, 1768), (3840, 2100)] {
                let plan = choose_window_scale(800, 600, driver, Some(bounds), None);
                assert_eq!(
                    plan,
                    WindowScalePlan {
                        window_scale: 1,
                        allow_highdpi: true,
                        upgrade_to_2x_if_unscaled: true,
                    },
                    "driver={driver}, bounds={bounds:?}"
                );
            }
        }
    }

    #[test]
    fn os_scaled_2x_displays_with_small_logical_bounds_do_not_upgrade() {
        // Wayland 2880x1800 @ 200% reports ~1440x870 logical bounds;
        // Wayland/macOS 4K @ 200% reports ~1920x1040. Both already get 2x
        // physical drawables from `allow_highdpi` alone.
        let wayland_2880_2x = choose_window_scale(800, 600, "wayland", Some((1440, 870)), None);
        assert_eq!(
            wayland_2880_2x,
            WindowScalePlan {
                window_scale: 1,
                allow_highdpi: true,
                upgrade_to_2x_if_unscaled: false,
            }
        );

        let cocoa_4k_2x = choose_window_scale(800, 600, "cocoa", Some((1920, 1040)), None);
        assert_eq!(
            cocoa_4k_2x,
            WindowScalePlan {
                window_scale: 1,
                allow_highdpi: true,
                upgrade_to_2x_if_unscaled: false,
            }
        );
    }

    #[test]
    fn screen_too_small_for_2x_does_not_overflow() {
        // 1920x1200 cannot fit 1200px + window chrome.
        let plan_1200 = choose_window_scale(800, 600, "x11", Some((1920, 1160)), None);
        assert_eq!(plan_1200.window_scale, 1);

        // Level editor (800x692) needs 1384 + 40 = 1424px height, so 2560x1400
        // stays 1x while 2880x1768 scales to 2x.
        let editor_1440p = choose_window_scale(800, 692, "x11", Some((2560, 1400)), None);
        assert_eq!(editor_1440p.window_scale, 1);

        let editor_2880 = choose_window_scale(800, 692, "wayland", Some((2880, 1768)), None);
        assert!(editor_2880.upgrade_to_2x_if_unscaled);
    }

    #[test]
    fn explicit_scale_override_is_respected() {
        let forced_1x = choose_window_scale(800, 600, "x11", Some((3840, 2100)), Some(1));
        assert_eq!(
            forced_1x,
            WindowScalePlan {
                window_scale: 1,
                allow_highdpi: false,
                upgrade_to_2x_if_unscaled: false,
            }
        );

        let forced_2x_x11 = choose_window_scale(800, 600, "x11", Some((1920, 1040)), Some(2));
        assert_eq!(
            forced_2x_x11,
            WindowScalePlan {
                window_scale: 2,
                allow_highdpi: true,
                upgrade_to_2x_if_unscaled: false,
            }
        );

        let forced_2x_wayland =
            choose_window_scale(800, 600, "wayland", Some((1920, 1040)), Some(2));
        assert_eq!(
            forced_2x_wayland,
            WindowScalePlan {
                window_scale: 1,
                allow_highdpi: true,
                upgrade_to_2x_if_unscaled: true,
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
