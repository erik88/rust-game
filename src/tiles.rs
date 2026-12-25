//! Tile types and their semantics. **This module is the canonical
//! documentation for what each tile id means** — AGENTS.md and the level
//! format docs in [`crate::level`] point here rather than repeating it.
//!
//! # The sprite sheet (tilemap.png)
//!
//! Sprites are 40x40 pixels, laid out six per row ([`SHEET_COLUMNS`]).
//! Counting 1-based, sprite 1 is at (0,0), sprite 2 at (40,0), sprite 7 at
//! (0,40), and so on — [`sheet_src_xy`] computes this. Most tile ids happen to
//! match their sheet position, but not all: [`tile_src_xy`] maps each gameplay
//! tile id to the literal pixel position of its sprite.

/// A position in the tile grid, `(column, row)`. Distinct from pixel (world)
/// coordinates, which are `f32` and 40x larger; see [`TILE_SIZE`].
pub type TilePos = (usize, usize);

/// The top-left pixel coordinate of a sprite within tilemap.png.
pub type SpriteXy = (i32, i32);

/// Width and height of a tile in pixels
pub const TILE_SIZE: f32 = 40.0;

pub const EMPTY: u32 = 0;
pub const SOLID: u32 = 1;
// Tile id 2 is unused (formerly a dark solid variant).
/// The player dies when touching this tile
pub const DEATH: u32 = 3;
/// Crumbling tile: starts decaying when touched (4 -> 5 -> 6 -> gone)
pub const CRUMBLE: u32 = 4;
pub const CRUMBLE_CRACKED: u32 = 5;
pub const CRUMBLE_VERY_CRACKED: u32 = 6;
/// Periodic tile, solid phase. Swaps with PERIODIC_GHOST every second.
pub const PERIODIC_SOLID: u32 = 7;
/// Periodic tile, phased-out (non-solid) phase
pub const PERIODIC_GHOST: u32 = 8;
/// Moving tiles: activate when stepped on, then travel in their direction
pub const MOVE_UP: u32 = 9;
pub const MOVE_RIGHT: u32 = 10;
pub const MOVE_DOWN: u32 = 11;
pub const MOVE_LEFT: u32 = 12;
/// Exit door, closed phase. Rendered as the CLOSED door sprite; the level can
/// only be completed once every coin has been collected, at which point the
/// door is drawn with the EXIT_OPEN sprite and touching it completes the level.
pub const EXIT: u32 = 13;
/// A collectible coin. Every coin in a level must be collected before its
/// exit door opens. Never stored in a level file as a separate tile - it is
/// placed with the `C` character.
pub const COIN: u32 = 14;
/// A path-following block. Render-only id: path blocks are declared with a
/// `block:` header, never stored in the tile grid, so this id exists purely to
/// select their sprite.
pub const PATH_BLOCK: u32 = 15;
/// Secret exit door, closed phase. Like [`EXIT`], but gated on the red coins
/// ([`RED_COIN`]) rather than the gold ones: it only opens (and is drawn with
/// the [`SECRET_EXIT_OPEN`] sprite) once every red coin has been collected.
/// Placed with the `S` character.
pub const SECRET_EXIT: u32 = 16;
/// A red collectible coin. Every red coin must be collected before the level's
/// secret exit doors open, independently of the gold [`COIN`]s. Placed with the
/// `R` character.
pub const RED_COIN: u32 = 17;
/// Cape powerup, placed with `K`; unlocks running until respawn.
pub const CAPE: u32 = 18;
/// Exit door, open phase. This is purely a render substitution for an [`EXIT`]
/// tile once all coins are gone; it never appears in the tile grid itself.
pub const EXIT_OPEN: u32 = 19;
/// Secret exit door, open phase. Render substitution for a [`SECRET_EXIT`] tile
/// once all red coins are gone; never stored in the tile grid itself.
pub const SECRET_EXIT_OPEN: u32 = 20;
/// A path-following death block. Render-only id: declared with a `deathblock:`
/// header, never stored in the tile grid, so this id exists purely to select
/// its sprite (non-solid, kills on touch with the same effects as [`DEATH`]).
pub const DEATH_PATH_BLOCK: u32 = 21;

/// Number of 40px sprites per row in tilemap.png.
pub const SHEET_COLUMNS: u32 = 6;
/// Number of 40px sprite rows in tilemap.png (240x280 sheet).
pub const SHEET_ROWS: u32 = 7;

/// Top-left pixel coordinate of the sprite at a 1-based sheet index, laid out
/// left-to-right then top-to-bottom (index 1 = (0,0), index 7 = (0,40)). Unlike
/// [`tile_src_xy`], which maps gameplay tile ids to their (possibly irregular)
/// sprite positions, this addresses the sheet purely by position so decorations
/// can reference *any* sprite regardless of gameplay meaning.
pub fn sheet_src_xy(index: u32) -> SpriteXy {
    let i = index.saturating_sub(1);
    let col = (i % SHEET_COLUMNS) as i32;
    let row = (i / SHEET_COLUMNS) as i32;
    (col * TILE_SIZE as i32, row * TILE_SIZE as i32)
}

/// Top-left pixel coordinate of a tile's graphic within tilemap.png. The sheet
/// is 240x280 (six 40px tiles per row, seven rows); these are the literal
/// positions of each sprite rather than offsets derived from the tile index.
pub fn tile_src_xy(tile_id: u32) -> SpriteXy {
    match tile_id {
        SOLID => (0, 0),
        DEATH => (80, 0),
        CRUMBLE => (120, 0),
        CRUMBLE_CRACKED => (160, 0),
        CRUMBLE_VERY_CRACKED => (200, 0),
        PERIODIC_SOLID => (0, 40),
        PERIODIC_GHOST => (40, 40),
        MOVE_UP => (80, 40),
        MOVE_RIGHT => (120, 40),
        MOVE_DOWN => (160, 40),
        MOVE_LEFT => (200, 40),
        EXIT => (0, 120),
        COIN => (40, 120),
        PATH_BLOCK => (0, 80),
        DEATH_PATH_BLOCK => (40, 80),
        EXIT_OPEN => (0, 160),
        SECRET_EXIT => (0, 200),
        SECRET_EXIT_OPEN => (0, 240),
        RED_COIN => (200, 160),
        _ => (0, 0),
    }
}

/// Whether the player and moving platforms collide with this tile type.
/// Uses an explicit allowlist so new non-solid or render-only tile ids cannot
/// accidentally become solid.
pub fn is_solid(tile_type: u32) -> bool {
    matches!(
        tile_type,
        SOLID
            | CRUMBLE
            | CRUMBLE_CRACKED
            | CRUMBLE_VERY_CRACKED
            | PERIODIC_SOLID
            | MOVE_UP
            | MOVE_RIGHT
            | MOVE_DOWN
            | MOVE_LEFT
            | PATH_BLOCK
    )
}

/// Whether this tile type is extracted from the grid as a moving platform
pub fn is_moving(tile_type: u32) -> bool {
    matches!(tile_type, MOVE_UP | MOVE_RIGHT | MOVE_DOWN | MOVE_LEFT)
}

/// Draw a side-on cape, trailing left from its collar, in the game and editor.
pub fn draw_cape(canvas: &mut sdl2::render::WindowCanvas, dst: sdl2::rect::Rect) {
    let pixel_rect = |x: i32, y: i32, width: i32, height: i32| {
        let left = x * dst.width() as i32 / 40;
        let top = y * dst.height() as i32 / 40;
        let right = (x + width) * dst.width() as i32 / 40;
        let bottom = (y + height) * dst.height() as i32 / 40;
        sdl2::rect::Rect::new(
            dst.x() + left,
            dst.y() + top,
            (right - left).max(1) as u32,
            (bottom - top).max(1) as u32,
        )
    };

    // Curved pixel contours: the shoulder hangs briefly, bows out to the
    // left, then curls back at the hem. The shaded edge follows the same bend.
    let contours = [
        (24, 28),
        (24, 28),
        (24, 28),
        (24, 28),
        (23, 27),
        (23, 27),
        (22, 27),
        (21, 26),
        (20, 26),
        (19, 25),
        (18, 25),
        (17, 24),
        (15, 24),
        (14, 23),
        (12, 23),
        (11, 22),
        (10, 22),
        (9, 21),
        (8, 21),
        (8, 20),
        (9, 20),
        (10, 19),
        (12, 19),
        (15, 18),
    ];
    for (y, (left, right)) in contours.into_iter().enumerate() {
        canvas.set_draw_color(sdl2::pixels::Color::RGB(190, 205, 220));
        let _ = canvas.fill_rect(pixel_rect(left, 8 + y as i32, right - left, 1));
        canvas.set_draw_color(sdl2::pixels::Color::RGB(255, 255, 255));
        let _ = canvas.fill_rect(pixel_rect(left + 2, 8 + y as i32, right - left - 2, 1));
    }
    canvas.set_draw_color(sdl2::pixels::Color::RGB(255, 169, 88));
    let _ = canvas.fill_rect(pixel_rect(25, 7, 5, 3));
}
