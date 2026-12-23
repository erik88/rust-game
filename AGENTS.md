# Working on this repo

## Commands

```bash
cargo run                      # run the game
cargo run --bin level_editor   # run the level editor
cargo test                     # run the whole test suite
```

- Game flags: `--start-level <index>` (0-based, filename order), `--levels-dir <dir>` (default `levels/`), `--scale <1|2>`.
- Editor flags: `--scale <1|2>`.
- Assets (`character.png`, `tilemap.png`) and `levels/` are loaded from the current working directory, so run cargo from the project root.
- Engine tests can be watched visually: `VISUALIZE_TEST=1 cargo test <name> -- --nocapture` (see `TEST_VISUALIZATION.md` / `visualize_test.sh`).

## Git workflow

- **Commit and push every change immediately** once verified.

## Module map

- `src/engine.rs` — `GameEngine`: per-frame orchestration (`step`), exit routing, death/respawn.
- `src/tilemap.rs` — `TileMap`: tile grid, dynamic world state (crumbling/periodic tiles, moving platforms, path blocks, coin/cape bookkeeping, effects), and rendering.
- `src/player.rs` — `Player`: input-driven physics, collision, platform riding/pushing, cape running, death/exit state machine.
- `src/tiles.rs` — **canonical** tile ids, gameplay semantics, and sprite-sheet positions (`tilemap.png`: 40×40 tiles, 6 per row, 1-based). Consult and update it there.
- `src/level.rs` — **canonical** ASCII level format (`LevelData::parse` / `to_text`) and directory loading (`id:`, `name:`, `exit:`, `block:`, `deco:`, `fgdeco:` headers and grid chars).
- `src/display.rs` — high-resolution / HiDPI window creation and crisp 1×1 → 2×2 nearest-neighbor scaling (`create_window_and_canvas`).
- `src/input.rs`, `src/time.rs`, `src/texture.rs` — SDL glue with test abstractions (`InputSource`, `TimeProvider`) and pure-Rust PNG loading (no `SDL2_image`).
- `src/bin/level_editor/` — level editor binary (`editor`, `layout`, `tools`, `path_edit`, `select`, `draw`, `font`).
- `tests/game_tests.rs` — engine-level integration tests (`TestRunner`).

## Invariants worth knowing

- **Update order:** `GameEngine::step` updates `tilemap` before `player`. Platform carry/push physics and regression tests depend on this ordering; tests reproduce it manually as `tilemap.update(dt); player.update(...)`.
- **Fixed 60 Hz physics step:** rendering runs at the display refresh rate (`present_vsync`), while `GameEngine::step` is only called with `time::FIXED_DT` (`1/60`) via `time::FixedTimestep`. Semi-implicit Euler gravity and per-step jump-cut damping are step-size dependent and tuned at 60 Hz. Input is sampled per rendered frame, so one-shot edges like `jump_pressed` must be latched until a physics step consumes them (see `src/main.rs`).
- **Logical resolution & scaling:** `SCREEN_WIDTH`/`SCREEN_HEIGHT` in `src/lib.rs` define the 1× logical play area (used by camera clamping and render culling). `display::create_window_and_canvas` calls `set_logical_size` so all game/UI rendering and editor mouse coordinates stay in 1× logical space even when scaled 2×.
- **Coin bookkeeping:** coin tiles must only be removed via `TileMap::collect_coins`, which keeps cached coin counts and door-open state in sync with the grid.
- **Render order:** base tiles → background decorations (`deco:`) → moving tiles/blocks → player → foreground decorations (`fgdeco:`).
