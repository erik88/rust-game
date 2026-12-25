//! Game Tests with Optional Visualization
//!
//! This test module provides comprehensive tests for the game engine.
//!
//! # Visualization
//!
//! Tests can be visualized by setting the `VISUALIZE_TEST` environment variable:
//!
//! ```bash
//! # Visualize a specific test
//! VISUALIZE_TEST=1 cargo test test_downward_platform_stays_inactive_while_player_on_solid_ground -- --nocapture
//!
//! # Visualize all tests (run one at a time)
//! VISUALIZE_TEST=1 cargo test --test game_tests -- --test-threads=1 --nocapture
//! ```
//!
//! When visualization is enabled:
//! - A window will open showing the game scene
//! - The test will run frame-by-frame with rendering
//! - The window will pause at the end, showing the final state
//! - Close the window or press ESC to continue to the next test

mod fixed_time;

use fixed_time::FixedTime;
use rustgame::engine::{GameEngine, OnDeath};
use rustgame::input::{InputSource, InputState, QueuedInput};
use rustgame::player::Player;
use rustgame::tilemap::TileMap;
use rustgame::time::TimeProvider;
use rustgame::{SCREEN_HEIGHT, SCREEN_WIDTH};
use std::env;

/// Test runner for game simulation
pub struct TestRunner {
    engine: GameEngine,
    input_source: QueuedInput,
    time_provider: FixedTime,
    visualize: bool,
    // Drop order matters: textures must be destroyed before the canvas/renderer
    // and SDL context that own them. Rust drops fields in declaration order.
    character_texture: Option<sdl2::render::Texture<'static>>,
    tilemap_texture: Option<sdl2::render::Texture<'static>>,
    canvas: Option<sdl2::render::WindowCanvas>,
    sdl_context: Option<sdl2::Sdl>,
}

impl TestRunner {
    pub fn new_with(player: Player, tilemap: TileMap) -> Self {
        let visualize = env::var("VISUALIZE_TEST").is_ok();
        let engine = GameEngine::new_with(player, tilemap, OnDeath::Stop);

        if visualize {
            Self::new_visualized(engine)
        } else {
            Self {
                engine,
                input_source: QueuedInput::new(),
                time_provider: FixedTime::new(),
                visualize: false,
                character_texture: None,
                tilemap_texture: None,
                canvas: None,
                sdl_context: None,
            }
        }
    }

    /// Create a new test runner with visualization enabled
    fn new_visualized(engine: GameEngine) -> Self {
        use rustgame::display;
        use rustgame::texture::load_png_texture;

        display::configure_dpi_hints();

        // Initialize SDL2
        let sdl_context = sdl2::init().expect("Failed to initialize SDL2");
        let video_subsystem = sdl_context.video().expect("Failed to get video subsystem");

        let canvas = display::create_window_and_canvas(
            &video_subsystem,
            "Test Visualization",
            SCREEN_WIDTH,
            SCREEN_HEIGHT,
            false,
            None,
        )
        .expect("Failed to create window/canvas");

        // Get the texture creator
        let texture_creator = canvas.texture_creator();

        let character_texture = load_png_texture(&texture_creator, "character.png")
            .expect("Failed to load character.png");
        let tilemap_texture =
            load_png_texture(&texture_creator, "tilemap.png").expect("Failed to load tilemap.png");

        // SAFETY: `character_texture` and `tilemap_texture` are declared before
        // `canvas` and `sdl_context` in `TestRunner`, so Rust always drops the
        // textures before the renderer and SDL context are torn down.
        let character_texture: sdl2::render::Texture<'static> =
            unsafe { std::mem::transmute(character_texture) };
        let tilemap_texture: sdl2::render::Texture<'static> =
            unsafe { std::mem::transmute(tilemap_texture) };

        Self {
            engine,
            input_source: QueuedInput::new(),
            time_provider: FixedTime::new(),
            visualize: true,
            character_texture: Some(character_texture),
            tilemap_texture: Some(tilemap_texture),
            canvas: Some(canvas),
            sdl_context: Some(sdl_context),
        }
    }

    /// Queue an input state for a specific frame number
    pub fn queue_input(&mut self, frame: usize, input: InputState) {
        self.input_source.queue_input(frame, input);
    }

    /// Render the current frame (if visualization is enabled)
    fn render(&mut self) {
        if !self.visualize {
            return;
        }

        if let (Some(canvas), Some(character_tex), Some(tilemap_tex)) = (
            &mut self.canvas,
            &self.character_texture,
            &self.tilemap_texture,
        ) {
            // Camera follows player, matching main.rs
            let (camera_x, camera_y) = self.engine.camera_position();
            let player = self.engine.player();
            let tilemap = self.engine.tilemap();

            // Clear the canvas with sky blue background
            canvas.set_draw_color(sdl2::pixels::Color::RGB(135, 206, 235));
            canvas.clear();

            // Render tilemap, player, and foreground layer (decorations + death sparkles)
            tilemap.render(canvas, tilemap_tex, camera_x, camera_y);
            player.render(canvas, character_tex, camera_x, camera_y);
            tilemap.render_foreground(canvas, tilemap_tex, camera_x, camera_y);

            // Present the rendered frame
            canvas.present();
        }
    }

    /// Run N frames of the game simulation
    /// Returns a reference to the engine for inspection
    pub fn run_frames(&mut self, count: usize) -> &GameEngine {
        for _ in 0..count {
            let delta_time = self.time_provider.delta_time();
            let input = self.input_source.poll();
            self.engine.step(&input, delta_time);

            // Render if visualization is enabled
            self.render();

            self.time_provider.wait_for_next_frame();
        }
        &self.engine
    }

    /// Pause and wait for user to close the window (if visualization is enabled)
    pub fn pause_for_inspection(&mut self) {
        if !self.visualize {
            return;
        }

        println!("Test visualization paused. Close the window to continue...");

        if let Some(ref sdl_context) = self.sdl_context {
            let mut event_pump = sdl_context.event_pump().expect("Failed to get event pump");

            'wait: loop {
                // Render one more time
                self.render();

                // Check for quit events
                for event in event_pump.poll_iter() {
                    use sdl2::event::Event;
                    match event {
                        Event::Quit { .. } => break 'wait,
                        Event::KeyDown {
                            keycode: Some(sdl2::keyboard::Keycode::Escape),
                            ..
                        } => break 'wait,
                        _ => {}
                    }
                }

                std::thread::sleep(std::time::Duration::from_millis(16));
            }
        }
    }

    /// Get reference to the game engine
    pub fn engine(&self) -> &GameEngine {
        &self.engine
    }

    /// Get mutable reference to the game engine
    pub fn engine_mut(&mut self) -> &mut GameEngine {
        &mut self.engine
    }
}

impl Drop for TestRunner {
    fn drop(&mut self) {
        // If visualization was enabled, pause at the end of the test
        if self.visualize {
            self.pause_for_inspection();
        }
    }
}

/// Helper function to create a tilemap from a 2D array of tile types
/// Moving platforms (tiles 9-12) are automatically extracted.
/// The grid is padded with empty space to the default level size (30x12) so
/// small test maps keep a roomy playable area.
pub fn create_tilemap(level_data: Vec<Vec<u32>>) -> TileMap {
    const DEFAULT_WIDTH: usize = 30;
    const DEFAULT_HEIGHT: usize = 12;

    let width = level_data
        .iter()
        .map(|row| row.len())
        .max()
        .unwrap_or(0)
        .max(DEFAULT_WIDTH);

    let mut tiles = level_data;
    for row in &mut tiles {
        row.resize(width, 0);
    }
    while tiles.len() < DEFAULT_HEIGHT {
        tiles.push(vec![0; width]);
    }

    TileMap::from_data(tiles)
}

mod tests {
    use super::*;

    #[test]
    fn test_player_falls_and_lands_on_tile() {
        #[rustfmt::skip]
        let mut runner = TestRunner::new_with(
            Player::new(0.0, 40.0),
            create_tilemap(vec![
                vec![0],
                vec![0],
                vec![1]
            ]),
        );

        // Record initial position
        let initial_y = runner.engine().player().y;

        // Run enough frames for player to fall and land
        runner.run_frames(10);

        let engine = runner.engine();
        let player = engine.player();

        // Player should have fallen (y increased)
        assert!(
            player.y > initial_y,
            "Player should have fallen from y={} to y={}",
            initial_y,
            player.y
        );

        // Player should be on ground
        assert!(player.on_ground, "Player should be on ground after falling");

        // Player's vertical velocity should be zero (stopped falling)
        assert_eq!(
            player.vel_y, 0.0,
            "Player should have zero vertical velocity when on ground"
        );

        // Player should have landed on top of a tile (y position should be stable)
        // Run a few more frames to ensure player stays in place
        let landed_y = player.y;
        runner.run_frames(10);
        let final_y = runner.engine().player().y;

        assert_eq!(
            landed_y, final_y,
            "Player should remain at y={} after landing, but is at y={}",
            landed_y, final_y
        );
    }

    #[test]
    fn test_player_rides_horizontally_moving_platform() {
        #[rustfmt::skip]
        let mut runner = TestRunner::new_with(
            Player::new(40.0, 2.0),
            create_tilemap(vec![
                vec![0, 0, 0, 0, 0],
                vec![0, 10, 0, 0, 0]
            ]),
        );

        // Run a few frames to let player fall and land on the platform
        runner.run_frames(2);

        // Verify player has landed on the platform
        assert!(
            runner.engine().player().on_ground,
            "Player should have landed on the platform"
        );

        // Record player's position after landing
        let player_landing_pos = runner.engine().player().position();

        // Run more frames - platform should be moving and carrying the player
        // Platform speed is 100 px/s, so in 0.5 seconds (30 frames) it should move ~50 pixels
        runner.run_frames(30);

        let final_pos = runner.engine().player().position();

        // Player should have moved significantly to the right with the platform
        let distance = final_pos - player_landing_pos;
        assert!(
            distance.x > 40.0,
            "Player should have moved right with platform (moved {} pixels, expected > 40)",
            distance.x
        );

        // Player should not have changed y position while riding the platform
        assert!(
            distance.y < 2.0,
            "Player should not have moved vertically with platform (moved {} pixels, expected < 2.0)",
            distance.y
        );

        // Player should still be on ground (riding the p latform)
        assert!(
            runner.engine().player().on_ground,
            "Player should still be on the platform"
        );

        // Player should have the same y-position as when landing
    }

    #[test]
    fn test_player_rides_upward_moving_platform() {
        #[rustfmt::skip]
        let mut engine = GameEngine::new_with(
            Player::new(52.0, 40.0),
            create_tilemap(vec![
                vec![0, 0, 0],
                vec![0, 0, 0],
                vec![0, 0, 0],
                vec![0, 0, 0],
                vec![0, 9, 0],
            ]),
            OnDeath::Stop,
        );

        // The game runs with real (variable) frame times, so riding must not
        // depend on exact 60fps timing. Use a 50fps frame time here.
        let dt = 0.02;
        let input = InputState::new();

        // Let the player fall from a height and land hard on the platform,
        // which activates it
        for _ in 0..20 {
            engine.step(&input, dt);
        }

        assert!(
            engine.player().on_ground,
            "Player should have landed on the platform"
        );

        let landing_y = engine.player().y;

        // Run 1 second - platform moves up at 100 px/s, carrying the player
        for _ in 0..50 {
            engine.step(&input, dt);
        }

        let player = engine.player();

        // Player should have been carried upwards with the platform
        let distance_up = landing_y - player.y;
        assert!(
            distance_up > 60.0,
            "Player should have been carried up by platform (moved {} pixels, expected > 60)",
            distance_up
        );

        // Player should still be riding the platform
        assert!(
            player.on_ground,
            "Player should still be standing on the platform"
        );

        // Player must not be stuck inside the platform - his feet should be
        // at (or above) the platform's top edge
        let platform = &engine.tilemap().moving_platforms[0];
        let player = engine.player();
        let player_bottom = player.y + player.height as f32;
        assert!(
            player_bottom <= platform.y + 1.0,
            "Player is stuck inside the platform (feet at {}, platform top at {})",
            player_bottom,
            platform.y
        );
    }

    #[test]
    fn test_completing_level_advances_to_next() {
        use rustgame::level::LevelData;

        // Level 1: spawn two tiles left of the exit door, which leads to level 2
        let level1 = LevelData::parse("id: one\nexit: 2,0 -> two\n\nP.E\n111").unwrap();
        // Level 2: distinct layout, spawn on the second row
        let level2 = LevelData::parse("id: two\n\n....\n.P..\n1111").unwrap();
        let mut engine = GameEngine::from_levels(vec![level1, level2], OnDeath::Stop).unwrap();

        let dt = 1.0 / 60.0;
        let mut input = InputState::new();
        input.right = true;

        // Walk right into the exit door (2 tiles at 150 px/s < 1 second)
        let mut reached_exit = false;
        for _ in 0..60 {
            engine.step(&input, dt);
            if engine.is_transitioning() {
                reached_exit = true;
                break;
            }
        }
        assert!(reached_exit, "Player should have reached the exit tile");
        assert_eq!(
            engine.current_level(),
            0,
            "Still on level 1 during transition"
        );

        // While the exit animation plays the level does not advance yet
        engine.step(&input, dt);
        assert!(
            engine.is_transitioning(),
            "Still playing the exit animation"
        );
        assert_eq!(
            engine.current_level(),
            0,
            "Level only advances once the exit animation finishes"
        );

        // After the transition the next level is loaded
        let input = InputState::new();
        for _ in 0..60 {
            engine.step(&input, dt);
        }
        assert!(!engine.is_transitioning(), "Transition should be over");
        assert_eq!(engine.current_level(), 1, "Level 2 should be loaded");
        assert!(
            !engine.is_stopped() && !engine.player().is_dead(),
            "Player should be alive at the start of level 2"
        );
    }

    #[test]
    fn test_cannot_enter_door_from_below() {
        use rustgame::level::LevelData;

        // An open door (no coins) floating at the top, ground far below. The
        // single column means the door, the player and the floor share x.
        let level = LevelData::parse("exit: 0,0 -> self\n\nE\n.\n.\n.\nP\n1").unwrap();
        let mut engine = GameEngine::from_levels(vec![level], OnDeath::Stop).unwrap();
        assert!(
            engine.tilemap().doors_open(),
            "a coinless level opens its door immediately"
        );

        let dt = 1.0 / 60.0;
        let input = InputState::new();

        // Place the player overlapping the door but with his feet hanging well
        // below its base (door spans y 0..40; feet at y+38 = 58). He must not
        // be able to enter from beneath.
        engine.player_mut().x = 12.0;
        engine.player_mut().y = 20.0;
        engine.player_mut().on_ground = false;
        engine.step(&input, dt);
        assert!(
            !engine.is_transitioning(),
            "feet below the door base must not trigger the exit"
        );

        // Now lift him so his feet are level with the door base (y+38 = 40).
        engine.player_mut().x = 12.0;
        engine.player_mut().y = 2.0;
        engine.player_mut().on_ground = true;
        engine.step(&input, dt);
        assert!(
            engine.is_transitioning(),
            "feet in line with the door base may enter"
        );
    }

    #[test]
    fn test_exit_animation_aligns_player_with_the_door_base() {
        use rustgame::level::LevelData;
        use rustgame::player::{PLAYER_HEIGHT, PLAYER_WIDTH};
        use rustgame::tiles::TILE_SIZE;

        // Spawn one tile left of the exit door, on flat ground.
        let level = LevelData::parse("exit: 2,0 -> self\n\nP.E\n111").unwrap();
        let mut engine = GameEngine::from_levels(vec![level], OnDeath::Stop).unwrap();

        let dt = 1.0 / 60.0;
        let mut input = InputState::new();
        input.right = true;

        // Walk into the door to kick off the exit animation.
        let mut reached = false;
        for _ in 0..60 {
            engine.step(&input, dt);
            if engine.is_transitioning() {
                reached = true;
                break;
            }
        }
        assert!(reached, "player should have reached the exit");

        // Let the alignment ease run; the world is otherwise frozen.
        let input = InputState::new();
        for _ in 0..30 {
            engine.step(&input, dt);
        }

        // The door is the tile at column 2, row 0. The player should be centred
        // horizontally on it with his feet resting on its base.
        let door_x = 2.0 * TILE_SIZE;
        let expected_x = door_x + (TILE_SIZE - PLAYER_WIDTH as f32) / 2.0;
        let expected_y = TILE_SIZE - PLAYER_HEIGHT as f32;
        let player = engine.player();
        assert!(
            (player.x - expected_x).abs() < 0.6,
            "player should be centred on the door (x = {}, expected {})",
            player.x,
            expected_x
        );
        assert!(
            (player.y - expected_y).abs() < 0.6,
            "player's feet should rest on the door base (y = {}, expected {})",
            player.y,
            expected_y
        );
    }

    #[test]
    fn cape_pickup_unlocks_running_and_respawns_after_death() {
        use rustgame::level::LevelData;
        use rustgame::tiles;
        let level = LevelData::parse("P.K.....................\n111111111111111111111111").unwrap();
        assert_eq!(LevelData::parse(&level.to_text()).unwrap().tiles, level.tiles);
        let mut engine = GameEngine::from_levels(vec![level], OnDeath::Respawn).unwrap();
        let input = InputState { right: true, run: true, ..InputState::new() };
        assert!(!engine.player().has_cape());
        for _ in 0..40 { engine.step(&input, 1.0 / 60.0); }
        assert!(engine.player().has_cape());
        assert_eq!(engine.player().vel_x, 260.0);
        assert_eq!(engine.tilemap().tiles[0][2], tiles::EMPTY);
        engine.player_mut().kill();
        for _ in 0..40 { engine.step(&InputState::new(), 1.0 / 60.0); }
        assert!(!engine.player().has_cape());
        assert_eq!(engine.tilemap().tiles[0][2], tiles::CAPE);
    }

    #[test]
    fn test_collecting_all_coins_opens_the_exit() {
        use rustgame::geometry::rect::Rect;
        use rustgame::geometry::vec2d::Vec2d;
        use rustgame::tiles;

        // A coin sitting next to an exit door.
        #[rustfmt::skip]
        let mut tilemap = create_tilemap(vec![
            vec![tiles::COIN, tiles::EXIT],
            vec![1, 1],
        ]);

        assert!(
            !tilemap.doors_open(),
            "the exit must stay closed while a coin is uncollected"
        );

        // Collect the coin sitting in tile (0, 0).
        let coin_rect = Rect::new(Vec2d::new(0.0, 0.0), Vec2d::new(40.0, 40.0));
        let collected = tilemap.collect_coins(&coin_rect);
        assert_eq!(collected, 1, "the overlapping coin should be collected");

        assert!(
            tilemap.doors_open(),
            "the exit opens once every coin is collected"
        );
        assert_eq!(
            tilemap.collect_coins(&coin_rect),
            0,
            "a collected coin is gone and cannot be collected again"
        );
    }

    #[test]
    fn test_exit_stays_closed_until_all_coins_are_collected() {
        use rustgame::level::LevelData;

        // Spawn, then a closed exit, then a coin further right, all on flat
        // ground wide enough that the player never falls off.
        let level =
            LevelData::parse("exit: 2,0 -> self\n\nP.E....C......\n11111111111111").unwrap();
        let mut engine = GameEngine::from_levels(vec![level], OnDeath::Stop).unwrap();
        let dt = 1.0 / 60.0;

        assert!(
            !engine.tilemap().doors_open(),
            "door starts closed - a coin is uncollected"
        );

        // Walk right, over the closed exit. It must not complete the level
        // while the coin past it is still uncollected.
        let mut input = InputState::new();
        input.right = true;
        for _ in 0..45 {
            engine.step(&input, dt);
        }
        assert!(!engine.tilemap().doors_open(), "coin not collected yet");
        assert!(
            !engine.is_transitioning(),
            "a closed exit must not complete the level"
        );

        // Keep going to collect the coin; the door then opens.
        for _ in 0..120 {
            engine.step(&input, dt);
            if engine.tilemap().doors_open() {
                break;
            }
        }
        assert!(
            engine.tilemap().doors_open(),
            "collecting the last coin opens the door"
        );
        assert!(
            !engine.is_transitioning(),
            "the player is past the exit, not standing on it"
        );

        // Head back left to the now-open exit to finish the level.
        input.right = false;
        input.left = true;
        let mut reached = false;
        for _ in 0..200 {
            engine.step(&input, dt);
            if engine.is_transitioning() {
                reached = true;
                break;
            }
        }
        assert!(
            reached,
            "an open exit completes the level when the player touches it"
        );
    }

    #[test]
    fn test_all_shipped_level_files_parse() {
        use rustgame::level::LevelData;

        let mut count = 0;
        for entry in std::fs::read_dir("levels").expect("levels directory should exist") {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "txt") {
                let text = std::fs::read_to_string(&path).unwrap();
                LevelData::parse(&text)
                    .unwrap_or_else(|e| panic!("{} failed to parse: {}", path.display(), e));
                count += 1;
            }
        }
        assert!(
            count >= 2,
            "Expected at least 2 level files, found {}",
            count
        );
    }

    #[test]
    fn test_shipped_levels_load_with_every_door_resolving() {
        // The shipped set must be internally consistent: every exit door points
        // at a level that exists in it. (load_dir only warns on a dangling
        // destination so a single level can be test-played in isolation, so this
        // test asserts the stronger guarantee directly for the shipped levels.)
        let levels = rustgame::level::load_dir("levels")
            .unwrap_or_else(|e| panic!("shipped levels failed to load: {}", e));
        assert!(
            levels.iter().all(|l| !l.id.is_empty()),
            "every level has an id"
        );
        let ids: std::collections::HashSet<&str> =
            levels.iter().map(|l| l.id.as_str()).collect();
        for level in &levels {
            for door in &level.exits {
                assert!(
                    door.dest == rustgame::level::END_DEST || ids.contains(door.dest.as_str()),
                    "{} routes a door to missing level '{}'",
                    level.id,
                    door.dest
                );
            }
        }
    }

    #[test]
    fn test_shipped_levels_round_trip_through_to_text() {
        // The level editor saves via LevelData::to_text; saving an unedited
        // level must not change its meaning (tiles, spawn, name).
        use rustgame::level::LevelData;

        for entry in std::fs::read_dir("levels").expect("levels directory should exist") {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|ext| ext != "txt") {
                continue;
            }
            let original = LevelData::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let reparsed = LevelData::parse(&original.to_text()).unwrap();

            assert_eq!(reparsed.name, original.name, "{}", path.display());
            assert_eq!(reparsed.spawn, original.spawn, "{}", path.display());
            assert_eq!(reparsed.tiles, original.tiles, "{}", path.display());
        }
    }

    #[test]
    fn test_shipped_levels_have_safe_spawn() {
        use rustgame::level::LevelData;

        for entry in std::fs::read_dir("levels").expect("levels directory should exist") {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|ext| ext != "txt") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let level = LevelData::parse(&text).unwrap();
            let mut engine = GameEngine::from_levels(vec![level], OnDeath::Stop).unwrap();

            // Let the player drop from the spawn point and settle
            let input = InputState::new();
            for _ in 0..120 {
                engine.step(&input, 1.0 / 60.0);
            }

            assert!(
                !engine.player().is_dead(),
                "{}: player dies right after spawning",
                path.display()
            );
            assert!(
                engine.is_player_on_ground(),
                "{}: player does not land on ground after spawning",
                path.display()
            );
        }
    }

    #[test]
    fn test_periodic_tiles_swap_every_second() {
        let mut tilemap = create_tilemap(vec![vec![7, 8]]);
        assert_eq!(tilemap.get_tile(0, 0), 7);
        assert_eq!(tilemap.get_tile(1, 0), 8);

        // After 0.9 seconds nothing has changed
        for _ in 0..54 {
            tilemap.update(1.0 / 60.0);
        }
        assert_eq!(
            tilemap.get_tile(0, 0),
            7,
            "Tile should not swap before 1 second"
        );
        assert_eq!(
            tilemap.get_tile(1, 0),
            8,
            "Tile should not swap before 1 second"
        );

        // After 1.05 seconds both tiles have swapped
        for _ in 0..9 {
            tilemap.update(1.0 / 60.0);
        }
        assert_eq!(
            tilemap.get_tile(0, 0),
            8,
            "Tile 7 should swap to 8 after 1 second"
        );
        assert_eq!(
            tilemap.get_tile(1, 0),
            7,
            "Tile 8 should swap to 7 after 1 second"
        );

        // After another second they swap back
        for _ in 0..60 {
            tilemap.update(1.0 / 60.0);
        }
        assert_eq!(
            tilemap.get_tile(0, 0),
            7,
            "Tile should swap back after 2 seconds"
        );
        assert_eq!(
            tilemap.get_tile(1, 0),
            8,
            "Tile should swap back after 2 seconds"
        );
    }

    #[test]
    fn test_player_falls_through_phased_out_periodic_tile() {
        // Player stands on a periodic tile with nothing below it
        #[rustfmt::skip]
        let mut runner = TestRunner::new_with(
            Player::new(12.0, 0.0),
            create_tilemap(vec![
                vec![0],
                vec![7],
            ]),
        );

        // Land on the tile while it is solid
        runner.run_frames(5);
        assert!(
            runner.engine().player().on_ground,
            "Player should stand on the periodic tile in its solid phase"
        );

        // After the tile phases out (1s) the player falls through and off
        // the screen (12 rows = 480px + 100px margin, well under 2.5s of falling)
        runner.run_frames(150);
        assert!(
            runner.engine().player().is_dead(),
            "Player should have fallen through the phased-out periodic tile"
        );
    }

    #[test]
    fn test_player_on_decaying_block_falls_through() {
        #[rustfmt::skip]
        let mut runner = TestRunner::new_with(
            Player::new(0.0, 2.0),
            create_tilemap(vec![
                vec![0],
                vec![4],
            ]),
        );

        // Run 1 frame to ensure player is settled on the block
        runner.run_frames(1);

        // Verify player is on ground and block is type 4
        assert!(
            runner.engine().player().on_ground,
            "Player should be standing on the decaying block"
        );

        // Decaying blocks take 1.0 seconds to fully disappear (60 frames at 60 FPS)
        // Let's run 65 frames to ensure it has fully decayed
        runner.run_frames(65);

        let engine = runner.engine();
        let player = engine.player();
        let tilemap = engine.tilemap();

        // Verify the block has disappeared (type 0 = empty)
        assert_eq!(
            tilemap.get_tile(0, 1),
            0,
            "Block should have disappeared (type 0) after 1 second"
        );

        // Verify player is no longer on ground (falling)
        assert!(
            !player.on_ground,
            "Player should be falling after block disappeared"
        );

        // Verify player has downward velocity (is falling)
        assert!(
            player.vel_y > 0.0,
            "Player should have positive (downward) velocity, but has vel_y={}",
            player.vel_y
        );

        // Verify player has moved down from where they were
        assert!(
            player.y > 2.0,
            "Player should have fallen from y={} to y={}",
            2.0,
            player.y
        );
    }

    #[test]
    fn test_moving_platform_pushes_player() {
        #[rustfmt::skip]
        let mut runner = TestRunner::new_with(
            Player::new(80.0, 42.0),
            create_tilemap(vec![
                vec![0, 0, 0, 0, 0],
                vec![10, 0, 0, 0, 0],
                vec![1, 1, 1, 1, 1],
            ])
        );

        // Run 1 frame to settle player on ground
        runner.run_frames(1);
        assert!(
            runner.engine().player().on_ground,
            "Player should be standing on ground"
        );

        // Manually activate the platform (simulate it already moving)
        runner.engine_mut().tilemap_mut().activate_platform(0, 1);

        // Record player's starting X position
        let start_x = runner.engine().player().x;

        // Run frames to let the platform move and push the player
        // Platform moves at 100 px/s to the right
        // Platform starts at x=400, player at x=480 (80 pixels apart)
        // Need at least 0.8 seconds (48 frames) for platform to reach player, plus extra to push
        runner.run_frames(60);

        let final_x = runner.engine().player().x;

        // Player should have been pushed to the right
        let distance_pushed = final_x - start_x;
        assert!(
            distance_pushed > 10.0,
            "Player should have been pushed right by platform (moved {} pixels, expected > 10)",
            distance_pushed
        );

        // Player should still be on ground (not knocked into the air)
        assert!(
            runner.engine().player().on_ground,
            "Player should still be on ground after being pushed"
        );
    }

    #[test]
    fn test_stopped_moving_platform_is_destroyed_after_delay() {
        // A right-moving platform at (0,1) with a solid wall at (2,1). The
        // platform travels right, collides with the wall and stops, and should
        // be destroyed one second later.
        #[rustfmt::skip]
        let mut tilemap = create_tilemap(vec![
            vec![0, 0, 0],
            vec![10, 0, 1],
        ]);

        tilemap.activate_platform(0, 1);
        assert_eq!(tilemap.moving_platforms.len(), 1);

        let dt = 1.0 / 60.0;

        // Let the platform reach the wall and stop (collision happens at ~0.42s).
        for _ in 0..40 {
            tilemap.update(dt);
        }
        assert_eq!(
            tilemap.moving_platforms.len(),
            1,
            "Platform should still exist shortly after stopping"
        );
        let platform = &tilemap.moving_platforms[0];
        assert_eq!(
            (platform.vel_x, platform.vel_y),
            (0.0, 0.0),
            "Platform should have stopped against the wall"
        );
        assert!(
            platform.destroy_timer().is_some(),
            "A stopped platform should be counting down to destruction"
        );

        // A full second after stopping the platform should be gone.
        for _ in 0..61 {
            tilemap.update(dt);
        }
        assert!(
            tilemap.moving_platforms.is_empty(),
            "Platform should be destroyed ~1s after it stopped"
        );
    }

    #[test]
    fn test_player_standing_on_solid_and_death_block_survives() {
        #[rustfmt::skip]
        let mut runner = TestRunner::new_with(
            Player::new(30.0, 2.0),
            create_tilemap(vec![
                vec![0, 0], // Empty space above for player
                vec![1, 3], // Solid block (1) and death block (3) side by side
            ])
        );

        // Run a few frames with no input - player should just stand there
        runner.run_frames(10);

        let player = runner.engine().player();
        assert!(!player.is_dead(), "Expected player to be alive.");
    }

    #[test]
    fn test_player_intersecting_death_block_dies() {
        #[rustfmt::skip]
        let mut runner = TestRunner::new_with(
            Player::new(12.0, 40.0),
            create_tilemap(vec![
                vec![0], // Empty space above
                vec![0], // Empty space above
                vec![3], // Death block at (0, 2)
            ])
        );

        // Run a few frames to let player fall and die
        runner.run_frames(5);

        // Player should have reset to spawn position
        assert!(
            runner.engine().player().is_dead(),
            "Expected player to be dead"
        );
    }

    #[test]
    fn test_holding_jump_produces_high_jump() {
        let player_start_y = 122.0;

        #[rustfmt::skip]
        let mut runner = TestRunner::new_with(
            Player::new(5.0, player_start_y),
            create_tilemap(vec![
                vec![0],
                vec![0],
                vec![0],
                vec![0],
                vec![1],
            ])
        );

        // Run 1 frame to settle player on ground
        runner.run_frames(1);
        assert!(
            runner.engine().player().on_ground,
            "Player should be standing on ground"
        );

        // Queue input: jump and HOLD jump button
        // This should produce a high jump (reduced gravity while holding)
        for frame in 1..=60 {
            let mut input = InputState::new();
            if frame == 1 {
                input.jump_pressed = true; // Press jump on first frame
            }
            input.jump = true; // Hold jump for all frames
            runner.queue_input(frame, input); // +1 because frame 0 was the settle frame
        }

        runner.run_frames(30);

        assert!(
            player_start_y - runner.engine().player().y > 80.0,
            "Holding jump should produce a high jump {} {}",
            player_start_y,
            runner.engine().player().y
        );
    }

    /// Regression test: holding the jump button down must not bounce the
    /// player. Once he lands, only a fresh press (a `jump_pressed` edge) may
    /// jump again - a held button leaves him standing on the ground.
    #[test]
    fn test_holding_jump_does_not_bounce_on_landing() {
        let player_start_y = 122.0;

        #[rustfmt::skip]
        let mut runner = TestRunner::new_with(
            Player::new(5.0, player_start_y),
            create_tilemap(vec![
                vec![0],
                vec![0],
                vec![0],
                vec![0],
                vec![1],
            ])
        );

        // Settle the player on the ground.
        runner.run_frames(1);
        assert!(runner.engine().player().on_ground);

        // Press once on frame 1, then keep the button held for a long time -
        // long enough to jump, land, and stay landed.
        for frame in 1..=180 {
            let mut input = InputState::new();
            input.jump_pressed = frame == 1;
            input.jump = true;
            runner.queue_input(frame, input);
        }

        // Let the jump play out and land.
        let mut landed_frame = None;
        for frame in 1..=180 {
            runner.run_frames(1);
            if landed_frame.is_none() && runner.engine().player().on_ground {
                landed_frame = Some(frame);
                continue;
            }
            // After the first landing he must never leave the ground again,
            // however long the button stays down.
            if landed_frame.is_some() {
                assert!(
                    runner.engine().player().on_ground,
                    "frame {frame}: holding jump re-jumped the player (y = {})",
                    runner.engine().player().y
                );
            }
        }

        assert!(
            landed_frame.is_some(),
            "player never landed back on the ground"
        );
    }

    /// Releasing and pressing again *does* jump: the fix above must not break
    /// ordinary repeated jumping.
    #[test]
    fn test_releasing_and_pressing_jump_again_jumps() {
        let player_start_y = 122.0;

        #[rustfmt::skip]
        let mut runner = TestRunner::new_with(
            Player::new(5.0, player_start_y),
            create_tilemap(vec![
                vec![0],
                vec![0],
                vec![0],
                vec![0],
                vec![1],
            ])
        );

        runner.run_frames(1);
        assert!(runner.engine().player().on_ground);

        // First jump, then let go and fall back down.
        let mut input = InputState::new();
        input.jump_pressed = true;
        input.jump = true;
        runner.queue_input(1, input);
        runner.run_frames(1);
        assert!(!runner.engine().player().on_ground, "first press should jump");

        // Button released for the rest of the flight.
        let mut frame = 2;
        while !runner.engine().player().on_ground && frame < 200 {
            runner.queue_input(frame, InputState::new());
            runner.run_frames(1);
            frame += 1;
        }
        assert!(runner.engine().player().on_ground, "player should have landed");

        // A fresh press on the ground jumps again.
        let mut input = InputState::new();
        input.jump_pressed = true;
        input.jump = true;
        runner.queue_input(frame, input);
        runner.run_frames(1);
        assert!(
            !runner.engine().player().on_ground,
            "a fresh press after landing should jump again"
        );
    }

    #[test]
    fn test_downward_platform_stays_inactive_while_player_on_solid_ground() {
        // Solid ground at (0,1) butted up against a downward platform at (1,1).
        #[rustfmt::skip]
        let mut runner = TestRunner::new_with(
            Player::new(24.0, 2.0),
            create_tilemap(vec![
                vec![0, 0],
                vec![1, 11],
            ]),
        );

        // Settle on the solid tile
        runner.run_frames(1);
        assert!(
            runner.engine().player().on_ground,
            "Player should start on solid ground"
        );

        // Walk right so the player steps partway onto the platform but still
        // overhangs the solid tile. A few frames at 150 px/s keep him straddling
        // the tile boundary at x=40.
        for frame in 1..=5 {
            let mut input = InputState::new();
            input.right = true;
            runner.queue_input(frame, input);
        }
        runner.run_frames(5);

        let player = runner.engine().player();
        // Sanity check the setup: the player is straddling - partly over the
        // solid tile (x < 40) and partly over the platform (x + width > 40)
        assert!(
            player.x < 40.0 && player.x + player.width as f32 > 40.0,
            "Test setup: player should be straddling the boundary (x={})",
            player.x
        );

        // The platform must stay dormant: the player is still propped up by the
        // solid tile and is not yet entirely standing on the platform.
        let platform = &runner.engine().tilemap().moving_platforms[0];
        assert!(
            !platform.is_active(),
            "Platform must stay dormant while the player is still supported by solid ground"
        );
        assert!(
            (platform.y - 40.0).abs() < 0.001,
            "A dormant platform should not have moved (y={})",
            platform.y
        );
    }

    #[test]
    fn test_downward_platform_activates_when_player_only_half_supported() {
        // A downward platform at (1,1) with open air to its left at (0,1).
        #[rustfmt::skip]
        let mut runner = TestRunner::new_with(
            Player::new(32.0, 2.0),
            create_tilemap(vec![
                vec![0, 0, 0],
                vec![0, 11, 0],
            ]),
        );

        // The player straddles the platform's left edge: half over open air at
        // (0,1), half resting on the platform at (1,1). Nothing else holds him up.
        let player = runner.engine().player();
        assert!(
            player.x < 40.0 && player.x + player.width as f32 > 40.0,
            "Test setup: player should be half on the platform (x={})",
            player.x
        );

        // With no solid ground beneath him the platform is his only support, so
        // it should activate right away and carry him downward.
        runner.run_frames(20);

        let platform = &runner.engine().tilemap().moving_platforms[0];
        assert!(
            platform.is_active(),
            "Platform must start moving - the player has no other support"
        );

        let player = runner.engine().player();
        assert!(
            player.y > 20.0,
            "Player should have been carried downward by the platform (y={})",
            player.y
        );
        assert!(
            player.on_ground,
            "Player should still be riding the platform"
        );
    }

    #[test]
    fn test_unstick_lets_player_walk_away_from_newly_solid_periodic_tile() {
        // Layout (3 cols x 2 rows, tile size 40 px):
        //   col:  0    1    2
        // row 0: [ ]  [8]  [ ]   <- tile (1,0) starts as PERIODIC_GHOST
        // row 1: [1]  [1]  [1]   <- solid floor
        //
        // Player (16 x 38 px) is placed so his right edge is 4 px inside
        // the ghost tile: x = 40 + 4 - 16 = 28, y = 2 (well above the floor).
        // Then the tile is flipped to PERIODIC_SOLID manually, mimicking the
        // moment the periodic timer fires. try_unstick must eject the player
        // leftward, after which walking left should succeed.

        use rustgame::player::{PLAYER_HEIGHT, PLAYER_WIDTH};
        use rustgame::tiles;

        const TILE_SIZE: f32 = 40.0;
        const OVERLAP: f32 = 4.0;

        let player_x = TILE_SIZE + OVERLAP - PLAYER_WIDTH as f32; // 28.0
        let player_y = TILE_SIZE - PLAYER_HEIGHT as f32 - 1.0; // sitting in row 0, just above floor

        let mut tilemap = create_tilemap(vec![
            vec![tiles::EMPTY, tiles::PERIODIC_GHOST, tiles::EMPTY],
            vec![tiles::SOLID, tiles::SOLID, tiles::SOLID],
        ]);

        // Simulate the periodic flip: ghost → solid while player is inside
        tilemap.tiles[0][1] = tiles::PERIODIC_SOLID;

        let mut player = Player::new(player_x, player_y);

        // try_unstick should push the player left so his right edge leaves the tile
        player.try_unstick(&tilemap);

        assert!(
            player.x + PLAYER_WIDTH as f32 <= TILE_SIZE,
            "right edge {:.1} should be <= {TILE_SIZE} after unstick",
            player.x + PLAYER_WIDTH as f32,
        );

        // Walking left must move the player further away, not leave him stuck
        let input = InputState {
            left: true,
            ..InputState::default()
        };
        let x_before = player.x;
        player.update(&input, &mut tilemap, 1.0 / 60.0);

        assert!(
            player.x < x_before,
            "player should have moved left after unstick, but x stayed at {:.1}",
            player.x,
        );
    }

    #[test]
    fn test_player_rides_path_block_along_open_path() {
        use rustgame::level::{LevelData, PathBlock};

        // A horizontal open path block at tile row 5 (top edge at y=200),
        // travelling between tiles (1,5) and (8,5). The player starts just above
        // the block's start so he falls onto it and is carried to the right.
        let grid = vec![vec![0u32; 12]; 12];
        let level = LevelData {
            id: String::new(),
            name: String::new(),
            spawn: (44.0, 150.0),
            tiles: grid,
            path_blocks: vec![PathBlock {
                points: vec![(1, 5), (8, 5)],
                closed: false,
                deadly: false,
            }],
            decorations: Vec::new(),
            exits: Vec::new(),
            camera_lock_bottom: false,
        };

        let mut runner = TestRunner::new_with(
            Player::new(level.spawn.0, level.spawn.1),
            TileMap::from_level(&level),
        );

        // Fall and settle onto the block (top edge at y=200).
        runner.run_frames(8);
        assert!(
            runner.engine().player().on_ground,
            "player should have landed on the path block"
        );
        let landed = runner.engine().player().position();

        // The block moves at 100 px/s; 30 frames (~0.5s) carries the player right.
        runner.run_frames(30);
        let moved = runner.engine().player().position() - landed;
        assert!(
            moved.x > 40.0,
            "player should be carried right by the path block (moved {} px)",
            moved.x
        );
        assert!(
            moved.y.abs() < 2.0,
            "player should not drift vertically while riding (moved {} px)",
            moved.y
        );
    }

    #[test]
    fn test_camera_lock_bottom_eases_out_and_back_and_snaps_on_respawn() {
        use rustgame::engine::OnDeath;
        use rustgame::level::LevelData;

        // 18-tile-tall level (720 px) vs 600 px screen => max_camera_y = 120.
        // Player spawns at row 6 (y = 242), which is inside the bottom area (>= 120)
        // but would normally pull the camera to y = 0 without the bottom lock.
        let mut rows = vec!["..........".to_string(); 18];
        rows[2].replace_range(0..4, "1111");
        rows[6].replace_range(1..2, "P");
        rows[7].replace_range(0..4, "1111");
        rows[17] = "1111111111".to_string();
        let text = format!("camera: lock-bottom\n\n{}\n", rows.join("\n"));
        let level = LevelData::parse(&text).unwrap();

        let mut engine = GameEngine::from_levels(vec![level], OnDeath::Respawn).unwrap();
        // Starts snapped to the bottom of the level (120).
        assert_eq!(engine.camera_position().1, 120);

        let idle = InputState::default();
        let dt = 1.0 / 60.0;
        for _ in 0..10 {
            engine.step(&idle, dt);
        }
        assert_eq!(
            engine.camera_position().1,
            120,
            "camera should stay bottom-locked while player remains in bottom area"
        );

        // Move the player onto the upper platform (row 1, y = 42 < 120).
        engine.player_mut().y = 42.0;
        engine.step(&idle, dt);
        let after_one_step = engine.camera_position().1;
        assert!(
            after_one_step < 120 && after_one_step > 0,
            "camera should ease smoothly upward rather than snapping (got {})",
            after_one_step
        );

        // Stay on the upper platform so the camera finishes easing to 0.
        for _ in 0..60 {
            engine.step(&idle, dt);
        }
        assert_eq!(
            engine.camera_position().1,
            0,
            "camera should settle at normal target (0) while player is above bottom area"
        );

        // Return the player to the lower platform (row 6, y = 242 >= 120): camera eases back to 120.
        engine.player_mut().y = 242.0;
        engine.step(&idle, dt);
        let returning = engine.camera_position().1;
        assert!(
            returning > 0 && returning < 120,
            "camera should ease smoothly back down when re-entering bottom area (got {})",
            returning
        );
        for _ in 0..60 {
            engine.step(&idle, dt);
        }
        assert_eq!(
            engine.camera_position().1,
            120,
            "camera should re-lock at bottom (120)"
        );

        // Move camera back up, then kill player and verify respawn snaps camera to 120.
        engine.player_mut().y = 42.0;
        for _ in 0..60 {
            engine.step(&idle, dt);
        }
        assert_eq!(engine.camera_position().1, 0);
        engine.player_mut().kill();
        for _ in 0..120 {
            engine.step(&idle, dt);
            if !engine.player().is_dead() {
                break;
            }
        }
        assert!(!engine.player().is_dead(), "player should have respawned");
        assert_eq!(
            engine.camera_position().1,
            120,
            "respawn should immediately snap camera back to bottom"
        );
    }

    #[test]
    fn test_moving_death_block_kills_player_on_touch() {
        // A moving death block starts at (3, 1) and sweeps left to (1, 1) where
        // the player is standing.
        let level =
            rustgame::level::LevelData::parse("deathblock: 3,1 1,1\n\n......\n.P....\n111111")
                .unwrap();
        let mut engine = GameEngine::from_levels(vec![level], OnDeath::Respawn).unwrap();
        let idle = InputState::default();
        let dt = 1.0 / 60.0;

        // Player is alive initially while the death block is still 2 tiles away.
        engine.step(&idle, dt);
        assert!(!engine.player().is_dead());

        // Step until the moving death block reaches the player (~0.8s = 48 frames).
        let mut died = false;
        for _ in 0..90 {
            engine.step(&idle, dt);
            if engine.player().is_dead() {
                died = true;
                break;
            }
        }
        assert!(died, "moving death block should kill the player on contact");

        // After the death animation completes, the player respawns and the
        // moving death block resets to its starting tile (3, 1).
        for _ in 0..120 {
            engine.step(&idle, dt);
            if !engine.player().is_dead() {
                break;
            }
        }
        assert!(!engine.player().is_dead(), "player should respawn");
        let block = &engine.tilemap().path_blocks()[0];
        assert!(
            (block.x - 120.0).abs() < 2.0,
            "moving death block should reset to its start position, got x={}",
            block.x
        );
    }

    #[test]
    fn test_moving_death_block_does_not_support_player_as_platform() {
        // Player spawns directly above a moving death block and falls onto it:
        // it must kill on contact rather than letting the player stand on top.
        let level = rustgame::level::LevelData::parse(
            "deathblock: 0,2 4,2\n\n.P....\n......\n......\n111111",
        )
        .unwrap();
        let mut engine = GameEngine::from_levels(vec![level], OnDeath::Stop).unwrap();
        let idle = InputState::default();
        let dt = 1.0 / 60.0;

        for _ in 0..60 {
            engine.step(&idle, dt);
            if engine.player().is_dead() {
                break;
            }
        }
        assert!(
            engine.player().is_dead(),
            "falling onto a moving death block should kill the player instead of supporting them"
        );
    }

    #[test]
    fn test_run_summary_tracks_gold_secret_exits_and_capes_across_levels_and_end_exit() {
        use rustgame::level::LevelData;
        use rustgame::tilemap::CollectibleCounts;

        // Level 1: 1 gold coin, 1 red coin, 1 cape, and a secret exit `S` to lv2.
        // Player collects all items and exits through the secret door.
        let lv1 = LevelData::parse(
            "id: lv1\nexit: 5,1 -> lv2\n\n.......\n.PCRKS.\n1111111",
        )
        .unwrap();
        // Level 2: 1 gold coin and 1 cape (placed behind spawn so the player skips it),
        // exiting through a normal door to `end` to complete the run.
        let lv2 = LevelData::parse(
            "id: lv2\nexit: 5,1 -> end\n\n.......\nK.P.CE.\n1111111",
        )
        .unwrap();
        // Unvisited branch level: its collectibles and secret exit still count toward the total.
        let branch = LevelData::parse(
            "id: branch\nexit: 6,1 -> end\n\n........\n.PCCRKS.\n11111111",
        )
        .unwrap();

        let mut engine = GameEngine::from_levels(vec![lv1, lv2, branch], OnDeath::Respawn).unwrap();
        let expected_total = CollectibleCounts {
            gold_coins: 4,
            secret_exits: 2,
            capes: 3,
        };
        assert_eq!(engine.run_summary().total, expected_total);
        assert_eq!(engine.run_summary().picked, CollectibleCounts::default());
        assert!(!engine.is_completed());

        let walk_right = InputState {
            right: true,
            ..InputState::new()
        };
        let dt = 1.0 / 60.0;

        // Clear level 1 via its secret exit -> advances to level 2.
        for _ in 0..300 {
            engine.step(&walk_right, dt);
            if engine.current_level() == 1 {
                break;
            }
        }
        assert_eq!(engine.current_level(), 1, "should have advanced to lv2");
        assert_eq!(
            engine.run_summary().picked,
            CollectibleCounts {
                gold_coins: 1,
                secret_exits: 1,
                capes: 1,
            }
        );

        // Clear level 2 (normal exit, skipping its cape) -> reaches `end` and completes the game.
        for _ in 0..300 {
            engine.step(&walk_right, dt);
            if engine.is_completed() {
                break;
            }
        }
        assert!(engine.is_completed(), "exiting to 'end' should complete the game");
        assert_eq!(
            engine.run_summary().picked,
            CollectibleCounts {
                gold_coins: 2,
                secret_exits: 1,
                capes: 1,
            }
        );
        assert_eq!(engine.run_summary().total, expected_total);

        // Restarting returns to the first level and resets picked counts.
        engine.restart();
        assert!(!engine.is_completed());
        assert_eq!(engine.current_level(), 0);
        assert_eq!(engine.run_summary().picked, CollectibleCounts::default());
        assert_eq!(engine.run_summary().total, expected_total);
    }

    #[test]
    fn test_death_respawn_resets_current_level_collectibles() {
        use rustgame::level::LevelData;
        use rustgame::tilemap::CollectibleCounts;

        let lv = LevelData::parse(
            "id: lv1\nexit: 6,1 -> end\n\n........\n.PCK3.E.\n11111111",
        )
        .unwrap();
        let mut engine = GameEngine::from_levels(vec![lv], OnDeath::Respawn).unwrap();
        let walk_right = InputState {
            right: true,
            ..InputState::new()
        };
        let idle = InputState::new();
        let dt = 1.0 / 60.0;

        // Walk right until the player collects the coin and cape, then hits the death tile.
        let mut saw_pickup = false;
        let mut died = false;
        for _ in 0..240 {
            engine.step(&walk_right, dt);
            if engine.run_summary().picked
                == (CollectibleCounts {
                    gold_coins: 1,
                    secret_exits: 0,
                    capes: 1,
                })
            {
                saw_pickup = true;
            }
            if engine.player().is_dead() {
                died = true;
                break;
            }
        }
        assert!(saw_pickup, "player should pick up both coin and cape before dying");
        assert!(died, "player should die on the death tile");

        // Wait for respawn and verify collectibles reset to 0.
        for _ in 0..120 {
            engine.step(&idle, dt);
            if !engine.player().is_dead() {
                break;
            }
        }
        assert!(!engine.player().is_dead(), "player should have respawned");
        assert_eq!(
            engine.run_summary().picked,
            CollectibleCounts::default(),
            "respawning must clear collectibles from the failed attempt"
        );
    }

    #[test]
    fn test_level_timer_tracks_per_level_and_total_time_across_run() {
        use rustgame::level::LevelData;

        let lv1 = LevelData::parse(
            "id: lv1\nname: First Stage\nexit: 3,1 -> lv2\n\n.....\n.P.E.\n11111",
        )
        .unwrap();
        let lv2 = LevelData::parse(
            "id: lv2\nname: Second Stage\nexit: 3,1 -> end\n\n.....\n.P.E.\n11111",
        )
        .unwrap();

        let mut engine = GameEngine::from_levels(vec![lv1, lv2], OnDeath::Respawn).unwrap();
        let walk_right = InputState {
            right: true,
            ..InputState::new()
        };
        let idle = InputState::new();
        let dt = 1.0 / 60.0;

        assert_eq!(engine.level_time(), 0.0);

        // Clear level 1 and check that its time was recorded and the live timer reset.
        let mut lv1_active_steps = 0usize;
        for _ in 0..300 {
            let active = !engine.is_transitioning();
            engine.step(&walk_right, dt);
            if active {
                lv1_active_steps += 1;
            }
            if engine.current_level() == 1 {
                break;
            }
        }
        assert_eq!(engine.current_level(), 1);
        assert_eq!(engine.level_time(), 0.0, "timer should reset on entering next level");

        let mid_summary = engine.run_summary();
        assert_eq!(mid_summary.level_times.len(), 1);
        assert_eq!(mid_summary.level_times[0].name, "First Stage");
        let expected_lv1 = lv1_active_steps as f32 * dt;
        assert!(
            (mid_summary.level_times[0].seconds - expected_lv1).abs() < 1e-3,
            "expected lv1 time ~{}, got {}",
            expected_lv1,
            mid_summary.level_times[0].seconds
        );

        // Idle for 0.5s in level 2 before walking to the final exit.
        for _ in 0..30 {
            engine.step(&idle, dt);
        }
        assert!((engine.level_time() - 0.5).abs() < 1e-3);

        for _ in 0..300 {
            engine.step(&walk_right, dt);
            if engine.is_completed() {
                break;
            }
        }
        assert!(engine.is_completed());

        let final_summary = engine.run_summary();
        assert_eq!(final_summary.level_times.len(), 2);
        assert_eq!(final_summary.level_times[0].name, "First Stage");
        assert_eq!(final_summary.level_times[1].name, "Second Stage");
        assert!(
            final_summary.level_times[1].seconds >= 0.5,
            "lv2 should include the 0.5s idle plus walking time"
        );
        let sum = final_summary.level_times[0].seconds + final_summary.level_times[1].seconds;
        assert!((final_summary.total_time - sum).abs() < 1e-4);

        // Stepping after completion must not advance total_time.
        for _ in 0..60 {
            engine.step(&idle, dt);
        }
        assert_eq!(engine.run_summary().total_time, final_summary.total_time);

        // Restarting clears all saved times and resets the live timer.
        engine.restart();
        assert_eq!(engine.level_time(), 0.0);
        assert!(engine.run_summary().level_times.is_empty());
        assert_eq!(engine.run_summary().total_time, 0.0);
    }
}
