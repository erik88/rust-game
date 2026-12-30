//! Level editor: browse and edit the level files in `levels/`.
//!
//! It renders each level the way the game does (tiles, moving platforms in
//! their starting positions, and the player at the spawn point) and lets you
//! paint tiles onto the grid. Edits are kept in memory per level and are only
//! written to disk when you save, so switching levels never loses work.
//!
//! The editor has five mutually-exclusive modes, switched with the grouped
//! toolbar buttons (or the keys noted below): Normal (paint tiles), Path (edit
//! path blocks), Deco (place decorations), Exit (route exit doors) and Select
//! (mark a rectangular block of tiles and drag it to move or copy it). The
//! bottom tool palette holds the world-building tiles in Normal mode and the
//! exit doors / coins in Exit mode.
//!
//! A level browser overlay (the `Lv n/m` toolbar button, or Tab) lists every
//! level by name; click a row to jump to it. The same list is reused in Exit
//! mode to pick a door's destination.
//!
//! The code is split by concern:
//! - [`editor`] - the [`Editor`](editor::Editor) state and the
//!   [`UICommand`](editor::UICommand) every key/button maps to
//! - [`layout`] - window/button layout and screen-to-tile mapping
//! - [`tools`] - the paintable tools and how they mutate the level
//! - [`path_edit`] - path-block (moving block) editing
//! - [`select`] - rectangular region select / move / copy
//! - [`draw`] - all rendering
//! - [`font`] - embedded 1-bit bitmap font for UI labels
//!
//! Run `cargo run --bin level_editor` from the project root; controls are
//! printed on startup (see [`print_controls`]).

mod draw;
mod editor;
mod layout;
mod path_edit;
mod reorder;
mod select;
#[cfg(test)]
mod testutil;
mod tools;

use sdl2::event::Event;
use sdl2::keyboard::{Keycode, Mod};
use sdl2::mouse::MouseButton;
use sdl2::pixels::Color;

use rustgame::display;
use rustgame::level;
use rustgame::texture::load_png_texture;
use rustgame::tiles;
use rustgame::time::{RealTime, TimeProvider};

use draw::{
    draw_camera_lock_line, draw_deco_picker, draw_decorations, draw_exit_menu, draw_exits,
    draw_grid, draw_hover, draw_hud, draw_level_overlay, draw_path_menu, draw_paths,
    draw_quit_confirm_banner, draw_selection, draw_title_dialog, draw_top_bar,
};
use editor::{Document, Editor, Mode, UICommand, key_command};
use layout::{TILE_AREA_TOP, VIEW_HEIGHT, VIEW_WIDTH};
use tools::Tool;

fn parse_scale_flag() -> Result<Option<u32>, String> {
    let mut args = std::env::args().skip(1);
    let mut scale = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--scale" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--scale requires a factor (1 or 2)".to_string())?;
                scale = Some(display::parse_scale_arg(&val)?);
            }
            other => {
                return Err(format!("unknown argument '{other}' (expected --scale <1|2>)"));
            }
        }
    }
    Ok(scale)
}

fn main() -> Result<(), String> {
    let scale = parse_scale_flag()?;

    let docs: Vec<Document> = level::load_dir_entries_lenient("levels")?
        .into_iter()
        .map(|(path, level, warnings)| {
            for w in &warnings {
                eprintln!("warning: {}: {} (repaired; press Ctrl+S to save)", path.display(), w);
            }
            Document {
                path,
                level,
                modified: !warnings.is_empty(),
            }
        })
        .collect();
    if docs.is_empty() {
        return Err("no level files found in levels/".to_string());
    }

    // Normal-mode palette: the world-building tiles. Exit doors and coins live in
    // the Exit-mode menu (`exit_palette`) instead, since they are edited there
    // alongside the door routing.
    let palette: Vec<Tool> = std::iter::once(Tool::Erase)
        .chain(std::iter::once(Tool::Spawn))
        // Tile id 2 is unused, so skip it when listing the paintable tiles.
        .chain(std::iter::once(Tool::Tile(tiles::SOLID)))
        .chain((tiles::DEATH..=tiles::MOVE_LEFT).map(Tool::Tile))
        .chain(std::iter::once(Tool::Tile(tiles::CAPE)))
        .collect();

    // Exit-mode palette: the exit doors (normal / secret) and the coins that gate
    // them. Painting a door here auto-syncs its `exit:` routing.
    let exit_palette: Vec<Tool> = vec![
        Tool::Erase,
        Tool::Tile(tiles::EXIT),
        Tool::Tile(tiles::SECRET_EXIT),
        Tool::Tile(tiles::COIN),
        Tool::Tile(tiles::RED_COIN),
    ];

    print_controls();

    display::configure_dpi_hints();

    let sdl_context = sdl2::init()?;
    let video_subsystem = sdl_context.video()?;

    // See the matching comment in the game's `main`: vsync stops tearing and
    // paces the loop against the display instead of a free-running timer, and
    // `create_window_and_canvas` handles crisp 1x1 -> 2x2 scaling on high-DPI
    // screens (SDL's logical size also scales mouse events back to 1x coords).
    let mut canvas = display::create_window_and_canvas(
        &video_subsystem,
        "Level Editor",
        VIEW_WIDTH,
        VIEW_HEIGHT,
        true,
        scale,
    )?;

    canvas.set_blend_mode(sdl2::render::BlendMode::Blend);

    let texture_creator = canvas.texture_creator();
    let character_texture = load_png_texture(&texture_creator, "character.png")?;
    let mut tilemap_texture = load_png_texture(&texture_creator, "tilemap.png")?;

    let mut event_pump = sdl_context.event_pump()?;
    let mut time_provider = RealTime::new();

    let mut editor = Editor::new(docs, palette, exit_palette);
    editor.update_title(&mut canvas);
    let mut text_input_active = false;

    'running: loop {
        let delta_time = time_provider.delta_time();

        for event in event_pump.poll_iter() {
            match event {
                Event::Quit { .. } => editor.quit = true,

                Event::TextInput { text, .. } if editor.is_editing_title() => {
                    editor.title_push_str(&text);
                }

                Event::KeyDown {
                    keycode: Some(key),
                    keymod,
                    ..
                } => {
                    let ctrl = keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
                    if editor.is_editing_title() {
                        match key {
                            Keycode::Return | Keycode::KpEnter => editor.confirm_title(),
                            Keycode::Escape => editor.cancel_title(),
                            Keycode::Backspace if ctrl => editor.title_clear(),
                            Keycode::U if ctrl => editor.title_clear(),
                            Keycode::Backspace => editor.title_backspace(),
                            _ => {}
                        }
                        continue;
                    }
                    if matches!(key, Keycode::LCtrl | Keycode::RCtrl) {
                        editor.pan.press(key);
                    }
                    let shift = keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
                    if key == Keycode::Escape && editor.overlay.is_some() {
                        // Esc dismisses an open overlay before it means "quit".
                        editor.execute(UICommand::CloseOverlay);
                    } else if editor.overlay == Some(editor::Overlay::Jump)
                        && (shift || ctrl)
                        && matches!(key, Keycode::Up | Keycode::Down)
                    {
                        editor.move_current_level(if key == Keycode::Up { -1 } else { 1 });
                    } else if editor.overlay.is_some()
                        && matches!(key, Keycode::Up | Keycode::Down)
                    {
                        editor.scroll_overlay(if key == Keycode::Up { -1 } else { 1 });
                    } else if let Some(cmd) = key_command(key, ctrl, shift, editor.mode) {
                        editor.execute(cmd);
                    } else if editor.overlay.is_none() {
                        editor.pan.press(key);
                    }
                }

                Event::KeyUp {
                    keycode: Some(key), ..
                } => {
                    editor.pan.release(key);
                }

                Event::MouseWheel { y, .. } if editor.overlay.is_some() => {
                    editor.scroll_overlay(-y);
                }

                Event::MouseMotion {
                    x, y, mousestate, ..
                } => {
                    editor.pointer_drag(x, y, mousestate.left(), mousestate.right());
                }

                Event::MouseButtonUp {
                    mouse_btn: MouseButton::Left,
                    ..
                } => {
                    editor.dragging = None;
                    if editor.mode == Mode::Select {
                        editor.finish_select_drag();
                    }
                }

                Event::MouseButtonDown {
                    mouse_btn, x, y, ..
                } => {
                    editor.pointer_down(mouse_btn, x, y);
                }

                _ => {}
            }
        }

        if editor.quit {
            break 'running;
        }

        if editor.is_editing_title() != text_input_active {
            text_input_active = editor.is_editing_title();
            if text_input_active {
                video_subsystem.text_input().start();
            } else {
                video_subsystem.text_input().stop();
            }
        }

        editor.apply_switch();
        editor.rebuild_if_dirty();
        editor.update_camera(delta_time);

        if editor.retitle {
            editor.update_title(&mut canvas);
            editor.retitle = false;
        }

        let camera_xi = editor.camera_x as i32;
        let camera_yi = editor.camera_y as i32;

        // Effective camera_y passed to render functions shifts tiles down by
        // TILE_AREA_TOP so they appear below the top toolbar.
        let render_cam_y = camera_yi - TILE_AREA_TOP;

        canvas.set_draw_color(Color::RGB(135, 206, 235));
        canvas.clear();
        editor
            .tilemap
            .render(&mut canvas, &tilemap_texture, camera_xi, render_cam_y);
        editor
            .player
            .render(&mut canvas, &character_texture, camera_xi, render_cam_y);
        // Foreground decorations draw over the player, just as in the game.
        editor
            .tilemap
            .render_foreground(&mut canvas, &tilemap_texture, camera_xi, render_cam_y);

        if editor.show_grid {
            draw_grid(&mut canvas, &editor.tilemap, camera_xi, render_cam_y);
        }
        draw_camera_lock_line(
            &mut canvas,
            &editor.docs[editor.current].level,
            camera_xi,
            render_cam_y,
        );
        draw_paths(
            &mut canvas,
            &editor.docs[editor.current].level,
            editor.active_block,
            editor.mode == Mode::Path,
            camera_xi,
            render_cam_y,
        );
        draw_decorations(
            &mut canvas,
            &editor.docs[editor.current].level,
            editor.mode == Mode::Deco,
            editor.deco_layer,
            camera_xi,
            render_cam_y,
        );
        draw_hover(
            &mut canvas,
            &editor.tilemap,
            editor.mouse,
            editor.mode == Mode::Deco,
            camera_xi,
            render_cam_y,
        );
        if editor.mode == Mode::Select {
            draw_selection(
                &mut canvas,
                &mut tilemap_texture,
                &editor.docs[editor.current].level,
                editor.selection,
                editor.select_drag,
                editor.mouse,
                camera_xi,
                render_cam_y,
            );
        }
        if editor.mode == Mode::Exit {
            draw_exits(
                &mut canvas,
                &editor.docs[editor.current].level,
                editor.selected_door,
                camera_xi,
                render_cam_y,
            );
        }
        if editor.mode == Mode::Deco {
            draw_deco_picker(&mut canvas, &tilemap_texture, editor.deco_sprite);
        }
        draw_hud(
            &mut canvas,
            &tilemap_texture,
            &character_texture,
            &editor.palette,
            editor.selected,
            editor.mode,
        );
        if editor.mode == Mode::Path {
            draw_path_menu(
                &mut canvas,
                &editor.docs[editor.current].level,
                editor.active_block,
                editor.start_new,
            );
        }
        if editor.mode == Mode::Exit {
            draw_exit_menu(
                &mut canvas,
                &tilemap_texture,
                &character_texture,
                &editor.docs[editor.current].level,
                &editor.exit_palette,
                editor.exit_tool,
                editor.selected_door,
            );
        }
        draw_top_bar(
            &mut canvas,
            &editor.docs,
            editor.current,
            editor.mode,
            editor.deco_layer,
            editor.is_editing_title(),
        );
        if editor.quit_confirm {
            draw_quit_confirm_banner(&mut canvas);
        }
        if let Some(overlay) = editor.overlay {
            draw_level_overlay(
                &mut canvas,
                &editor.docs,
                editor.current,
                overlay,
                editor.overlay_scroll,
            );
        }
        if let Some(draft) = &editor.editing_title {
            draw_title_dialog(&mut canvas, draft, &editor.docs[editor.current].level.id);
        }

        canvas.present();
        time_provider.wait_for_next_frame();
    }

    Ok(())
}

fn print_controls() {
    println!("Level Editor controls:");
    println!("  Left mouse  : paint selected tool      Right mouse : erase");
    println!("  Click palette bar to pick a tool       , / . (PgUp/PgDn): prev/next level");
    println!("  Toolbar resize arrows   : left-click=grow edge, right-click=shrink edge");
    println!("  Arrows / WASD: pan camera              Home        : scroll to start");
    println!("  Ctrl+Arrow  : grow canvas at that edge Ctrl+Shift+Arrow: shrink that edge");
    println!("  G           : toggle grid              Ctrl+S      : save level");
    println!("  C / Y-LOCK  : toggle camera bottom Y-lock (hides area above bottom screen until entered)");
    println!("  T / TITLE   : edit the current level's title");
    println!(
        "  Modes (toolbar/keys): F1 Normal tiles | F2 path blocks | F3 decorations | F4 exit doors | F5 select"
    );
    println!(
        "  Levels      : the 'Lv' button or Tab opens the level browser; click to jump, ^/v or Shift+Up/Down to reorder"
    );
    println!(
        "  Normal mode : click palette bar to pick a tool, left-click paints, right-click erases"
    );
    println!("                (world tiles only; exit doors and coins moved to Exit mode)");
    println!("  Path mode   : left-click adds points / drags points & edges, right-click deletes");
    println!("                N new block, L open/close loop, X solid/deadly, Tab cycle, Del remove block");
    println!("                (bottom bar shows +NEW, LOOP, DEADLY, DEL buttons and active block status)");
    println!(
        "  Deco mode   : click picker to choose a sprite, left-click places, right-click erases"
    );
    println!(
        "                deco button / F3: 1st press = background layer, further presses toggle bg/fg"
    );
    println!(
        "  Exit mode   : palette bar paints E/S exit doors and C/R gold/red coins (right-click erases);"
    );
    println!(
        "                left-clicking an existing door selects it (or converts E<->S), then Set dest routes it"
    );
    println!(
        "  Select mode : left-drag marks a tile block, drag from inside it to move (Ctrl-drag copies);"
    );
    println!("                right-click clears the selection, Delete erases the marked tiles");
    println!("  Esc / Q     : quit (Esc first closes an open level browser; press twice if unsaved)");
}
