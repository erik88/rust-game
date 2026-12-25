// On Windows release builds, use the GUI subsystem so launching the game does
// not also open a console window. Debug builds keep the console for panic/log
// output, and this has no effect on other platforms.
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

use rustgame::display;
use rustgame::engine::{GameEngine, OnDeath};
use rustgame::input::{InputSource, InputState, SdlInput};
use rustgame::level;
use rustgame::summary;
use rustgame::texture::load_png_texture;
use rustgame::time::{FIXED_DT, FixedTimestep, RealTime, TimeProvider};
use rustgame::{SCREEN_HEIGHT, SCREEN_WIDTH};

fn parse_args() -> Result<(usize, String, Option<u32>), String> {
    let mut args = std::env::args().skip(1);
    let mut start = 0usize;
    let mut levels_dir = "levels".to_string();
    let mut scale = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--start-level" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--start-level requires a level index".to_string())?;
                start = val
                    .parse()
                    .map_err(|_| format!("invalid --start-level value '{val}'"))?;
            }
            "--levels-dir" => {
                levels_dir = args
                    .next()
                    .ok_or_else(|| "--levels-dir requires a directory path".to_string())?;
            }
            "--scale" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--scale requires a factor (1 or 2)".to_string())?;
                scale = Some(display::parse_scale_arg(&val)?);
            }
            other => {
                return Err(format!(
                    "unknown argument '{other}' (expected --start-level <index>, --levels-dir <dir>, or --scale <1|2>)"
                ));
            }
        }
    }

    Ok((start, levels_dir, scale))
}

fn set_window_title(canvas: &mut sdl2::render::WindowCanvas, engine: &GameEngine) {
    let title = match engine.current_level_name() {
        Some(name) if !name.is_empty() => format!("Platform Game - {}", name),
        _ => "Platform Game".to_string(),
    };
    let _ = canvas.window_mut().set_title(&title);
}

/// When launched from a macOS `.app` bundle (e.g. double-clicked in Finder),
/// the working directory is `/`, so the relative asset paths (character.png,
/// tilemap.png, levels/) don't resolve. In that case switch into the bundle's
/// Resources directory, where the build script places the assets. During normal
/// `cargo run` development there is no bundle, so this is a no-op.
#[cfg(target_os = "macos")]
fn chdir_to_bundle_resources() {
    if let Ok(exe) = std::env::current_exe() {
        // exe lives at <App>.app/Contents/MacOS/<binary>
        if let Some(macos_dir) = exe.parent() {
            let resources = macos_dir.join("../Resources");
            if resources.join("tilemap.png").exists() {
                let _ = std::env::set_current_dir(&resources);
            }
        }
    }
}

fn main() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    chdir_to_bundle_resources();

    // Parse CLI flags before creating the window so bad arguments fail fast.
    let (start, levels_dir, scale) = parse_args()?;

    // Configure crisp nearest-neighbor scaling and Windows DPI awareness before
    // initialising SDL video.
    display::configure_dpi_hints();

    // Initialize SDL2
    let sdl_context = sdl2::init()?;
    let video_subsystem = sdl_context.video()?;
    let controller_subsystem = sdl_context.game_controller()?;

    // Create the window and accelerated vsync canvas, automatically scaling
    // 1x1 -> 2x2 on high-DPI displays. `present_vsync` makes `canvas.present()`
    // block until the display's next refresh, which both stops the frame from
    // being torn mid-scanout and paces the loop in step with the panel — a
    // software timer running free at 60 Hz drifts against the refresh and
    // periodically shows a frame twice.
    let mut canvas = display::create_window_and_canvas(
        &video_subsystem,
        "Platform Game",
        SCREEN_WIDTH,
        SCREEN_HEIGHT,
        true,
        scale,
    )?;

    // Get the texture creator
    let texture_creator = canvas.texture_creator();

    // Load textures
    let character_texture = load_png_texture(&texture_creator, "character.png")?;
    let tilemap_texture = load_png_texture(&texture_creator, "tilemap.png")?;

    // Create game engine with all levels from the levels/ directory
    let mut engine =
        GameEngine::from_levels_at(level::load_dir(&levels_dir)?, start, OnDeath::Respawn)?;

    let mut input = SdlInput::new(sdl_context.event_pump()?, controller_subsystem);
    let mut time_provider = RealTime::new();
    let mut timestep = FixedTimestep::new();
    // Input is sampled once per rendered frame but physics runs on its own
    // clock, so a frame can render without stepping at all (on a 120 Hz display
    // that is every other frame). `jump_pressed` is a one-shot edge, and
    // dropping it on such a frame would swallow the jump outright, so it is
    // latched here until a step actually consumes it.
    let mut pending_jump_pressed = false;

    // Keep the window title in sync with the current level's name
    set_window_title(&mut canvas, &engine);
    let mut titled_level = engine.current_level();

    'running: loop {
        let delta_time = time_provider.delta_time();

        let input_state = input.poll();
        if input.should_quit() {
            break 'running;
        }

        if engine.is_completed() {
            // Drain accumulated timestep so restarting begins cleanly.
            let _ = timestep.steps_for(delta_time);
            pending_jump_pressed = false;
            if input.confirm_pressed() {
                engine.restart();
                set_window_title(&mut canvas, &engine);
                titled_level = engine.current_level();
            }
        } else {
            // Update game engine on the fixed physics clock
            pending_jump_pressed |= input_state.jump_pressed;
            for _ in 0..timestep.steps_for(delta_time) {
                let step_input = InputState {
                    jump_pressed: pending_jump_pressed,
                    ..input_state.clone()
                };
                engine.step(&step_input, FIXED_DT);
                pending_jump_pressed = false;
            }
        }

        // Update the window title when the level changes
        if engine.current_level() != titled_level {
            set_window_title(&mut canvas, &engine);
            titled_level = engine.current_level();
        }

        // Camera follows player (or stays bottom-locked when configured)
        let (camera_x, camera_y) = engine.camera_position();
        let player = engine.player();
        let tilemap = engine.tilemap();

        // Clear the canvas with sky blue background
        canvas.set_draw_color(sdl2::pixels::Color::RGB(135, 206, 235));
        canvas.clear();

        // Render tilemap
        tilemap.render(&mut canvas, &tilemap_texture, camera_x, camera_y);

        // Render player
        player.render(&mut canvas, &character_texture, camera_x, camera_y);

        // Foreground decorations draw over the player, coins and platforms
        tilemap.render_foreground(&mut canvas, &tilemap_texture, camera_x, camera_y);

        // End-of-game summary overlay once the final level is cleared, or live
        // per-level timer HUD during gameplay.
        if engine.is_completed() {
            let run_summary = engine.run_summary();
            summary::render(&mut canvas, &tilemap_texture, &run_summary);
        } else {
            summary::render_timer_hud(&mut canvas, engine.level_time());
        }

        // Present the rendered frame
        canvas.present();

        // Wait for next frame to maintain 60 Hz
        time_provider.wait_for_next_frame();
    }

    Ok(())
}
