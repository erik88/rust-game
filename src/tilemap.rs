use crate::geometry::rect::Rect;
use crate::geometry::vec2d::Vec2d;
use crate::level::{DecoLayer, Decoration, LevelData};
use crate::tiles::{self, TILE_SIZE};
use sdl2::pixels::Color;
use sdl2::render::{BlendMode, Texture, WindowCanvas};
use std::collections::{HashMap, HashSet};

// How long each phase of a periodic tile (7/8) lasts
const PERIODIC_TILE_INTERVAL: f32 = 1.0;

// Remaining lifetime of a crumbling tile in each decay state. A freshly
// touched tile (4) lives 1.0s in total, passing through the cracked states
// (5, 6) on the way to disappearing.
const CRUMBLE_TIME_FRESH: f32 = 1.0;
const CRUMBLE_TIME_CRACKED: f32 = 0.6;
const CRUMBLE_TIME_VERY_CRACKED: f32 = 0.3;

// Speed of activated moving platforms, in pixels per second
const PLATFORM_SPEED: f32 = 100.0;

// How long a moving platform lingers after it collides and stops before it is
// destroyed
const PLATFORM_DESTROY_DELAY: f32 = 1.0;

// Open exit doors pulse with a slow, soft breathing glow over this period.
const EXIT_GLOW_PERIOD: f32 = 2.6;

// Coins idle most of the time, then play a quick two-frame shimmer. The cycle
// repeats every COIN_ANIM_INTERVAL seconds, with each extra sprite shown for
// COIN_ANIM_FRAME seconds before the coin lands back on its normal graphic.
const COIN_ANIM_INTERVAL: f32 = 5.0;
const COIN_ANIM_FRAME: f32 = 0.25;

// The coin graphic is a circle centered in its 40x40 tile; collision uses a
// square of this size inscribed in that circle rather than the full tile, so
// the player only collects it when actually overlapping the coin.
const COIN_DIAMETER: f32 = 24.0;

// When a coin is collected it plays a brief two-frame sparkle in its place.
// The frames live at these pixel coordinates in tilemap.png and each shows for
// COIN_COLLECT_FRAME seconds.
const COIN_COLLECT_FRAME: f32 = 0.2;
const COIN_COLLECT_SPRITES: [tiles::SpriteXy; 2] = [(80, 160), (120, 160)];

// Pixel coordinates in tilemap.png of the animation-only sprites that do not
// correspond to a tile id.
//
// The two extra coin sprites shown during the idle shimmer.
const COIN_SHIMMER_SPRITES: [tiles::SpriteXy; 2] = [(40, 160), (40, 200)];
// The red coin's two idle-shimmer sprites (its base is at tiles::RED_COIN).
const RED_COIN_SHIMMER_SPRITES: [tiles::SpriteXy; 2] = [(200, 200), (200, 240)];
// The angry-face sprite a death tile shows after it has killed the player.
const DEATH_HIT_SPRITE: tiles::SpriteXy = (40, 0);
// The two-frame sparkle flashed at the exact point a death tile was touched. It
// plays its two sprites in a 1-2-1-2 sequence, each shown DEATH_TOUCH_FRAME
// seconds, then disappears.
const DEATH_TOUCH_FRAME: f32 = 0.1;
const DEATH_TOUCH_SPRITES: [tiles::SpriteXy; 2] = [(80, 200), (120, 200)];
const DEATH_TOUCH_SEQUENCE: [usize; 4] = [0, 1, 0, 1];

/// What kind of moving block a [`MovingPlatform`] is. The two kinds share all
/// their player physics (ride on top, push, crush) but move for different
/// reasons, and each variant only carries the state that its kind actually
/// uses — a path block has no activation flag or destroy timer by construction.
#[derive(Clone)]
enum Behavior {
    /// A directional platform extracted from the grid (tiles 9-12): dormant
    /// until the player steps on it, then travels in its direction until it
    /// collides and self-destructs.
    OneShot {
        active: bool,
        /// Grid cell the platform started in, so [`TileMap::reset`] can clear
        /// that cell in the restored grid.
        original_tile: (i32, i32),
        /// Time left before a stopped platform is destroyed; `None` until it
        /// collides with something.
        destroy_timer: Option<f32>,
    },
    /// A block that endlessly follows a fixed path (a `block:` header line).
    /// Always in motion; never collide-stops.
    Path(PathState),
}

#[derive(Clone)]
pub struct MovingPlatform {
    pub x: f32,
    pub y: f32,
    pub tile_type: u32, // tiles::MOVE_UP/RIGHT/DOWN/LEFT, tiles::PATH_BLOCK, or tiles::DEATH_PATH_BLOCK
    pub vel_x: f32,
    pub vel_y: f32,
    behavior: Behavior,
}

impl MovingPlatform {
    pub fn rect(&self) -> Rect {
        Rect::new(Vec2d::new(self.x, self.y), Vec2d::new(TILE_SIZE, TILE_SIZE))
    }

    /// Whether the platform is currently in motion (or would move next frame).
    /// Path blocks are always active; one-shot platforms only after the player
    /// has stepped on them.
    pub fn is_active(&self) -> bool {
        match &self.behavior {
            Behavior::OneShot { active, .. } => *active,
            Behavior::Path(_) => true,
        }
    }

    /// Time left until a stopped one-shot platform is destroyed. `None` while
    /// it has not collided yet, and always `None` for path blocks.
    pub fn destroy_timer(&self) -> Option<f32> {
        match &self.behavior {
            Behavior::OneShot { destroy_timer, .. } => *destroy_timer,
            Behavior::Path(_) => None,
        }
    }
}

/// The traversal state of a path-following block: the ordered control points
/// (in pixel top-left coordinates) and where along them the block currently is.
#[derive(Clone)]
pub struct PathState {
    /// Control points in path order, as pixel top-left positions.
    points: Vec<Vec2d>,
    /// Whether the path wraps from the last point back to the first.
    closed: bool,
    /// Index of the control point the block is currently moving toward.
    target: usize,
    /// For open paths, whether we are travelling toward higher indices. Unused
    /// for closed loops, which always advance forward with wraparound.
    forward: bool,
}

impl PathState {
    /// Pick the next control point to head for once the current target is
    /// reached. Closed paths wrap around; open paths reverse at each end.
    fn advance(&mut self) {
        let last = self.points.len() - 1;
        if self.closed {
            self.target = (self.target + 1) % self.points.len();
        } else if self.forward {
            if self.target == last {
                self.forward = false;
                self.target = last - 1;
            } else {
                self.target += 1;
            }
        } else if self.target == 0 {
            self.forward = true;
            self.target = 1;
        } else {
            self.target -= 1;
        }
    }
}

const CAPE_EFFECT_DURATION: f32 = 0.45;

/// Scattered pixels pulled into the player after collecting a cape.
#[derive(Clone)]
struct CapeEffect {
    center: Vec2d,
    timer: f32,
}

/// A transient sparkle played at a coin tile right after collection.
#[derive(Clone)]
struct CoinEffect {
    tile_x: usize,
    tile_y: usize,
    timer: f32,
}

/// A transient sparkle flashed where the player touched a death tile. Its centre
/// sits on the tile's border, on the line from the tile centre toward the player
/// at the moment of contact.
#[derive(Clone)]
struct DeathEffect {
    center: Vec2d, // world-pixel point the 40x40 sprite is centred on
    timer: f32,
}

/// Counts of tracked run goals in a level or across a run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CollectibleCounts {
    pub gold_coins: usize,
    pub secret_exits: usize,
    pub capes: usize,
}

impl CollectibleCounts {
    pub fn from_grid(tiles: &[Vec<u32>]) -> Self {
        Self {
            gold_coins: count_tiles(tiles, tiles::COIN),
            secret_exits: count_tiles(tiles, tiles::SECRET_EXIT),
            capes: count_tiles(tiles, tiles::CAPE),
        }
    }
}

/// How many tiles of the given type a grid holds.
fn count_tiles(tiles: &[Vec<u32>], tile: u32) -> usize {
    tiles.iter().flatten().filter(|&&t| t == tile).count()
}

/// The point on a 40x40 death block's border where its touch sparkle is centred:
/// the intersection of the square's edge with the line from its centre to
/// `player_center`. Falls back to the block centre if the player sits exactly on
/// it.
fn death_touch_point_from_origin(origin: Vec2d, player_center: Vec2d) -> Vec2d {
    let half = TILE_SIZE / 2.0;
    let center = Vec2d::new(origin.x + half, origin.y + half);
    let dx = player_center.x - center.x;
    let dy = player_center.y - center.y;
    // Scale the direction so it just reaches the square's edge (Chebyshev norm).
    let max = dx.abs().max(dy.abs());
    if max == 0.0 {
        return center;
    }
    let t = half / max;
    Vec2d::new(center.x + dx * t, center.y + dy * t)
}

fn death_touch_point((tx, ty): (usize, usize), player_center: Vec2d) -> Vec2d {
    death_touch_point_from_origin(
        Vec2d::new(tx as f32 * TILE_SIZE, ty as f32 * TILE_SIZE),
        player_center,
    )
}

pub struct TileMap {
    pub width: usize,
    pub height: usize,
    /// The tile grid. Coin tiles must only be removed through
    /// [`collect_coins`](Self::collect_coins), which keeps the cached coin
    /// counts (and thus the door-open state) in step with the grid.
    pub tiles: Vec<Vec<u32>>,
    original_tiles: Vec<Vec<u32>>, // Store original state for reset
    disappearing_tiles: HashMap<(usize, usize), f32>, // (x, y) -> time remaining
    pub moving_platforms: Vec<MovingPlatform>,
    original_platforms: Vec<MovingPlatform>, // Store original platform positions for reset
    path_blocks: Vec<MovingPlatform>,        // Blocks that endlessly follow a fixed path
    original_path_blocks: Vec<MovingPlatform>, // Original path-block state for reset
    periodic_timer: f32,                     // Shared clock for periodic tiles (7/8)
    coin_timer: f32,                         // Shared clock for the coin shimmer animation
    exit_glow_timer: f32,                    // Shared clock for open-exit soft glow pulse
    // Uncollected coins and capes, cached so per-frame door-open checks and
    // run-summary bookkeeping don't rescan the grid. Kept in sync by
    // collect_coins/collect_cape/reset.
    gold_coins: usize,
    red_coins: usize,
    capes: usize,
    initial_collectibles: CollectibleCounts,
    triggered_death_tiles: HashSet<(usize, usize)>, // Death tiles the player has hit this life
    triggered_death_blocks: HashSet<usize>,         // Moving death blocks (index in path_blocks) hit this life
    coin_effects: Vec<CoinEffect>,                  // Sparkles playing where coins were collected
    cape_effects: Vec<CapeEffect>,
    death_effects: Vec<DeathEffect>, // Sparkles playing where death tiles were touched
    decorations: Vec<Decoration>,    // Render-only sprites; never affect gameplay
}

pub struct Tile {
    pub tile_type: u32,
    pub x: usize,
    pub y: usize,
}

impl Tile {
    pub fn get_bounding_rect(&self) -> Rect {
        Rect::new(
            Vec2d::new(self.x as f32 * TILE_SIZE, self.y as f32 * TILE_SIZE),
            Vec2d::new(TILE_SIZE, TILE_SIZE),
        )
    }
}

impl TileMap {
    /// Build a tilemap from a tile grid. Moving platform tiles (9-12) are
    /// extracted from the grid into dynamic platforms.
    pub fn from_data(level_data: Vec<Vec<u32>>) -> Self {
        let height = level_data.len();
        let width = level_data.first().map_or(0, |row| row.len());

        // Extract moving platforms from the static grid
        let mut platforms = Vec::new();
        let mut tiles = level_data.clone();

        for (y, row) in level_data.iter().enumerate() {
            for (x, &tile) in row.iter().enumerate() {
                if tiles::is_moving(tile) {
                    platforms.push(MovingPlatform {
                        x: x as f32 * TILE_SIZE,
                        y: y as f32 * TILE_SIZE,
                        tile_type: tile,
                        vel_x: 0.0,
                        vel_y: 0.0,
                        behavior: Behavior::OneShot {
                            active: false,
                            original_tile: (x as i32, y as i32),
                            destroy_timer: None,
                        },
                    });
                    tiles[y][x] = tiles::EMPTY;
                }
            }
        }

        let initial_collectibles = CollectibleCounts::from_grid(&tiles);
        let red_coins = count_tiles(&tiles, tiles::RED_COIN);

        Self {
            width,
            height,
            original_tiles: level_data,
            tiles,
            disappearing_tiles: HashMap::new(),
            moving_platforms: platforms.clone(),
            original_platforms: platforms,
            path_blocks: Vec::new(),
            original_path_blocks: Vec::new(),
            periodic_timer: 0.0,
            coin_timer: 0.0,
            exit_glow_timer: 0.0,
            gold_coins: initial_collectibles.gold_coins,
            red_coins,
            capes: initial_collectibles.capes,
            initial_collectibles,
            triggered_death_tiles: HashSet::new(),
            triggered_death_blocks: HashSet::new(),
            coin_effects: Vec::new(),
            cape_effects: Vec::new(),
            death_effects: Vec::new(),
            decorations: Vec::new(),
        }
    }

    /// Build a tilemap from a parsed level: its tile grid plus any path-
    /// following blocks declared in `block:` headers and decorative sprites
    /// declared in `deco:` headers.
    pub fn from_level(level: &LevelData) -> Self {
        let mut map = Self::from_data(level.tiles.clone());
        map.decorations = level.decorations.clone();
        for def in &level.path_blocks {
            if def.points.len() < 2 {
                continue;
            }
            let points: Vec<Vec2d> = def
                .points
                .iter()
                .map(|&(x, y)| Vec2d::new(x as f32 * TILE_SIZE, y as f32 * TILE_SIZE))
                .collect();
            let start = points[0];
            map.path_blocks.push(MovingPlatform {
                x: start.x,
                y: start.y,
                tile_type: if def.deadly {
                    tiles::DEATH_PATH_BLOCK
                } else {
                    tiles::PATH_BLOCK
                },
                vel_x: 0.0,
                vel_y: 0.0,
                behavior: Behavior::Path(PathState {
                    points,
                    closed: def.closed,
                    target: 1,
                    forward: true,
                }),
            });
        }
        map.original_path_blocks = map.path_blocks.clone();
        map
    }

    pub fn reset(&mut self) {
        // Restore all tiles to original state (but platforms are not in the grid)
        self.tiles = self.original_tiles.clone();
        for platform in &self.original_platforms {
            if let Behavior::OneShot {
                original_tile: (x, y),
                ..
            } = platform.behavior
            {
                self.tiles[y as usize][x as usize] = tiles::EMPTY;
            }
        }
        self.disappearing_tiles.clear();
        self.moving_platforms = self.original_platforms.clone();
        self.path_blocks = self.original_path_blocks.clone();
        self.periodic_timer = 0.0;
        self.coin_timer = 0.0;
        self.exit_glow_timer = 0.0;
        self.gold_coins = self.initial_collectibles.gold_coins;
        self.red_coins = count_tiles(&self.tiles, tiles::RED_COIN);
        self.capes = self.initial_collectibles.capes;
        self.triggered_death_tiles.clear();
        self.triggered_death_blocks.clear();
        self.coin_effects.clear();
        self.cape_effects.clear();
        self.death_effects.clear();
    }

    /// Every tile of the given type currently in the grid, with its position.
    pub fn tiles_of_type(&self, t: u32) -> impl Iterator<Item = Tile> + '_ {
        self.tiles.iter().enumerate().flat_map(move |(y, row)| {
            row.iter()
                .enumerate()
                .filter(move |&(_, &tile_type)| tile_type == t)
                .map(move |(x, &tile_type)| Tile { tile_type, x, y })
        })
    }

    /// Every solid moving block the player physically interacts with: the
    /// one-shot moving platforms and the non-deadly path-following blocks.
    /// Moving death blocks are excluded here because they are non-solid and
    /// kill on touch via [`trigger_death_tiles`](Self::trigger_death_tiles).
    pub fn platforms(&self) -> impl Iterator<Item = &MovingPlatform> {
        self.moving_platforms.iter().chain(
            self.path_blocks
                .iter()
                .filter(|b| b.tile_type != tiles::DEATH_PATH_BLOCK),
        )
    }

    /// All path-following blocks (both solid and deadly), in declaration order.
    pub fn path_blocks(&self) -> &[MovingPlatform] {
        &self.path_blocks
    }

    pub fn update(&mut self, delta_time: f32) {
        self.update_periodic_tiles(delta_time);
        self.update_crumbling_tiles(delta_time);
        self.update_moving_platforms(delta_time);
        self.update_path_blocks(delta_time);
        self.coin_timer = (self.coin_timer + delta_time) % COIN_ANIM_INTERVAL;
        self.exit_glow_timer = (self.exit_glow_timer + delta_time) % EXIT_GLOW_PERIOD;

        // Advance coin-collection sparkles and drop them once both frames played
        let total = COIN_COLLECT_FRAME * COIN_COLLECT_SPRITES.len() as f32;
        for effect in &mut self.coin_effects {
            effect.timer += delta_time;
        }
        self.coin_effects.retain(|effect| effect.timer < total);
        for effect in &mut self.cape_effects {
            effect.timer += delta_time;
        }
        self.cape_effects
            .retain(|effect| effect.timer < CAPE_EFFECT_DURATION);
    }

    /// All periodic tiles swap between their solid and ghost phase on a
    /// shared clock, so they blink in a predictable rhythm
    fn update_periodic_tiles(&mut self, delta_time: f32) {
        self.periodic_timer += delta_time;
        while self.periodic_timer >= PERIODIC_TILE_INTERVAL {
            self.periodic_timer -= PERIODIC_TILE_INTERVAL;

            for row in &mut self.tiles {
                for tile in row.iter_mut() {
                    match *tile {
                        tiles::PERIODIC_SOLID => *tile = tiles::PERIODIC_GHOST,
                        tiles::PERIODIC_GHOST => *tile = tiles::PERIODIC_SOLID,
                        _ => {}
                    }
                }
            }
        }
    }

    /// Touched crumbling tiles decay through their cracked states and
    /// finally disappear
    fn update_crumbling_tiles(&mut self, delta_time: f32) {
        let mut to_remove = Vec::new();

        for ((x, y), timer) in self.disappearing_tiles.iter_mut() {
            *timer -= delta_time;

            if *timer <= 0.0 {
                self.tiles[*y][*x] = tiles::EMPTY;
                to_remove.push((*x, *y));
            } else if *timer <= CRUMBLE_TIME_VERY_CRACKED {
                self.tiles[*y][*x] = tiles::CRUMBLE_VERY_CRACKED;
            } else if *timer <= CRUMBLE_TIME_CRACKED {
                self.tiles[*y][*x] = tiles::CRUMBLE_CRACKED;
            }
            // Above CRUMBLE_TIME_CRACKED the tile stays in its fresh state
        }

        for key in to_remove {
            self.disappearing_tiles.remove(&key);
        }
    }

    /// Active platforms travel in their direction until they hit a solid
    /// tile; platforms that leave the playable area are removed
    fn update_moving_platforms(&mut self, delta_time: f32) {
        let mut platforms_to_remove = Vec::new();

        let grid = &self.tiles;
        let width = self.width;
        let height = self.height;

        for (i, platform) in self.moving_platforms.iter_mut().enumerate() {
            let Behavior::OneShot {
                active,
                destroy_timer,
                ..
            } = &mut platform.behavior
            else {
                continue;
            };
            if !*active {
                continue;
            }

            // A platform that already collided is winding down to destruction;
            // count it down and remove it once the delay elapses.
            if let Some(timer) = destroy_timer.as_mut() {
                *timer -= delta_time;
                if *timer <= 0.0 {
                    platforms_to_remove.push(i);
                }
                continue;
            }

            platform.x += platform.vel_x * delta_time;
            platform.y += platform.vel_y * delta_time;

            // Remove platforms that are completely outside the playable area
            if platform.x + TILE_SIZE < 0.0
                || platform.x > width as f32 * TILE_SIZE
                || platform.y + TILE_SIZE < 0.0
                || platform.y > height as f32 * TILE_SIZE
            {
                platforms_to_remove.push(i);
                continue;
            }

            // Stop the platform when it overlaps a solid tile. Use floor() so
            // negative coordinates don't truncate toward zero and falsely hit
            // column/row 0 after exiting the top/left edge.
            let left = (platform.x / TILE_SIZE).floor() as i32;
            let right = ((platform.x + TILE_SIZE - 1.0) / TILE_SIZE).floor() as i32;
            let top = (platform.y / TILE_SIZE).floor() as i32;
            let bottom = ((platform.y + TILE_SIZE - 1.0) / TILE_SIZE).floor() as i32;

            let mut collided = false;
            for ty in top..=bottom {
                for tx in left..=right {
                    if tx >= 0
                        && ty >= 0
                        && tx < width as i32
                        && ty < height as i32
                        && tiles::is_solid(grid[ty as usize][tx as usize])
                    {
                        collided = true;
                        break;
                    }
                }
                if collided {
                    break;
                }
            }

            if collided {
                platform.vel_x = 0.0;
                platform.vel_y = 0.0;
                *destroy_timer = Some(PLATFORM_DESTROY_DELAY);
            }
        }

        // Remove in reverse to preserve indices
        for i in platforms_to_remove.iter().rev() {
            self.moving_platforms.remove(*i);
        }
    }

    /// Advance each path-following block along its control points at a constant
    /// speed, turning corners and reversing or looping at the ends. `vel_x`/
    /// `vel_y` are set to the block's velocity on its current segment so the
    /// player's carry/push logic (which reads them) works just as it does for
    /// the one-shot moving platforms.
    fn update_path_blocks(&mut self, delta_time: f32) {
        for block in &mut self.path_blocks {
            let Behavior::Path(path) = &mut block.behavior else {
                continue;
            };

            let mut pos = Vec2d::new(block.x, block.y);
            let mut remaining = PLATFORM_SPEED * delta_time;
            // Direction of the last segment travelled this frame, used to expose
            // the block's velocity for the player carry/push logic.
            let mut dir = Vec2d::new(0.0, 0.0);

            // A frame may cross several short segments; keep moving until the
            // budget is spent. The bound guards against spinning forever should a
            // degenerate (zero-length) segment ever slip through validation.
            for _ in 0..path.points.len() {
                if remaining <= 0.0 {
                    break;
                }
                let target = path.points[path.target];
                let to = target - pos;
                let dist = (to.x * to.x + to.y * to.y).sqrt();

                if dist <= remaining {
                    pos = target;
                    remaining -= dist;
                    if dist > 0.0 {
                        dir = Vec2d::new(to.x / dist, to.y / dist);
                    }
                    path.advance();
                } else {
                    dir = Vec2d::new(to.x / dist, to.y / dist);
                    pos.x += dir.x * remaining;
                    pos.y += dir.y * remaining;
                    remaining = 0.0;
                }
            }

            block.x = pos.x;
            block.y = pos.y;
            block.vel_x = dir.x * PLATFORM_SPEED;
            block.vel_y = dir.y * PLATFORM_SPEED;
        }
    }

    /// Activate the (inactive) platform occupying the given tile position
    pub fn activate_platform(&mut self, tile_x: i32, tile_y: i32) {
        for platform in &mut self.moving_platforms {
            let Behavior::OneShot { active, .. } = &mut platform.behavior else {
                continue;
            };
            if *active {
                continue;
            }
            let px = (platform.x / TILE_SIZE) as i32;
            let py = (platform.y / TILE_SIZE) as i32;
            if px != tile_x || py != tile_y {
                continue;
            }

            *active = true;
            let (vel_x, vel_y) = match platform.tile_type {
                tiles::MOVE_UP => (0.0, -PLATFORM_SPEED),
                tiles::MOVE_RIGHT => (PLATFORM_SPEED, 0.0),
                tiles::MOVE_DOWN => (0.0, PLATFORM_SPEED),
                tiles::MOVE_LEFT => (-PLATFORM_SPEED, 0.0),
                _ => (0.0, 0.0),
            };
            platform.vel_x = vel_x;
            platform.vel_y = vel_y;
            break;
        }
    }

    /// Start the decay of a crumbling tile at the given position (no-op for
    /// other tile types or tiles already decaying)
    pub fn touch_tile(&mut self, tile_x: i32, tile_y: i32) {
        if tile_x < 0 || tile_y < 0 || tile_x >= self.width as i32 || tile_y >= self.height as i32 {
            return;
        }

        let x = tile_x as usize;
        let y = tile_y as usize;
        let remaining = match self.tiles[y][x] {
            tiles::CRUMBLE => CRUMBLE_TIME_FRESH,
            tiles::CRUMBLE_CRACKED => CRUMBLE_TIME_CRACKED,
            tiles::CRUMBLE_VERY_CRACKED => CRUMBLE_TIME_VERY_CRACKED,
            _ => return,
        };
        self.disappearing_tiles.entry((x, y)).or_insert(remaining);
    }

    /// Collect capes and keep their collapsing pixel rings centred on the player.
    pub fn collect_cape(&mut self, player_bounds: &Rect) -> bool {
        let center = Vec2d::new(
            player_bounds.position.x + player_bounds.size.x / 2.0,
            player_bounds.position.y + player_bounds.size.y / 2.0,
        );
        for effect in &mut self.cape_effects {
            effect.center = center;
        }
        let hits: Vec<_> = self
            .tiles_of_type(tiles::CAPE)
            .filter(|tile| player_bounds.intersects(&tile.get_bounding_rect().shrink(8.0)))
            .map(|tile| (tile.x, tile.y))
            .collect();
        for &(x, y) in &hits {
            self.tiles[y][x] = tiles::EMPTY;
            self.capes = self.capes.saturating_sub(1);
            self.cape_effects.push(CapeEffect { center, timer: 0.0 });
        }
        !hits.is_empty()
    }

    /// Collectibles present in this level before anything was picked up.
    pub fn initial_collectibles(&self) -> CollectibleCounts {
        self.initial_collectibles
    }

    /// Collectibles picked up so far in the current attempt of this level.
    /// (`secret_exits` is always `0` here because secret exit usage is recorded
    /// by `GameEngine` when a secret door is entered.)
    pub fn collected_counts(&self) -> CollectibleCounts {
        CollectibleCounts {
            gold_coins: self
                .initial_collectibles
                .gold_coins
                .saturating_sub(self.gold_coins),
            secret_exits: 0,
            capes: self.initial_collectibles.capes.saturating_sub(self.capes),
        }
    }

    /// Remove every coin the player's bounding box overlaps - gold and red alike,
    /// each opening its own door type. Returns the number collected this frame.
    pub fn collect_coins(&mut self, player_bounds: &Rect) -> u32 {
        let mut collected = 0;
        let inset = (TILE_SIZE - COIN_DIAMETER) / 2.0;
        for coin_type in [tiles::COIN, tiles::RED_COIN] {
            let hits: Vec<(usize, usize)> = self
                .tiles_of_type(coin_type)
                .filter(|tile| player_bounds.intersects(&tile.get_bounding_rect().shrink(inset)))
                .map(|tile| (tile.x, tile.y))
                .collect();
            for (x, y) in hits {
                self.tiles[y][x] = tiles::EMPTY;
                match coin_type {
                    tiles::COIN => self.gold_coins -= 1,
                    _ => self.red_coins -= 1,
                }
                self.coin_effects.push(CoinEffect {
                    tile_x: x,
                    tile_y: y,
                    timer: 0.0,
                });
                collected += 1;
            }
        }
        collected
    }

    /// Mark every death tile or moving death block the player's bounds overlap
    /// as "triggered" so it renders its hit sprite and spawns the touch sparkle
    /// until the level resets. Returns whether any death tile or moving death
    /// block was hit.
    pub fn trigger_death_tiles(&mut self, player_bounds: &Rect) -> bool {
        let mut hit = false;
        let player_center = Vec2d::new(
            player_bounds.position.x + player_bounds.size.x / 2.0,
            player_bounds.position.y + player_bounds.size.y / 2.0,
        );
        let touched: Vec<(usize, usize)> = self
            .tiles_of_type(tiles::DEATH)
            .filter(|tile| player_bounds.intersects(&tile.get_bounding_rect()))
            .map(|tile| (tile.x, tile.y))
            .collect();
        for pos in touched {
            // Only spawn the touch sparkle the first time this tile is hit.
            if self.triggered_death_tiles.insert(pos) {
                self.death_effects.push(DeathEffect {
                    center: death_touch_point(pos, player_center),
                    timer: 0.0,
                });
            }
            hit = true;
        }
        for (i, block) in self.path_blocks.iter().enumerate() {
            if block.tile_type == tiles::DEATH_PATH_BLOCK && player_bounds.intersects(&block.rect())
            {
                if self.triggered_death_blocks.insert(i) {
                    self.death_effects.push(DeathEffect {
                        center: death_touch_point_from_origin(
                            Vec2d::new(block.x, block.y),
                            player_center,
                        ),
                        timer: 0.0,
                    });
                }
                hit = true;
            }
        }
        hit
    }

    /// Advance the death-touch sparkles and drop them once their animation has
    /// played out. Called while the player is mid-death, when the rest of the
    /// tilemap is frozen and [`update`](Self::update) does not run.
    pub fn update_death_effects(&mut self, delta_time: f32) {
        let total = DEATH_TOUCH_FRAME * DEATH_TOUCH_SEQUENCE.len() as f32;
        for effect in &mut self.death_effects {
            effect.timer += delta_time;
        }
        self.death_effects.retain(|effect| effect.timer < total);
    }

    /// How many uncollected gold coins remain in the level.
    pub fn coins_remaining(&self) -> usize {
        self.gold_coins
    }

    /// How many uncollected red coins remain in the level.
    pub fn red_coins_remaining(&self) -> usize {
        self.red_coins
    }

    /// Normal exit doors stay shut until every gold coin has been collected.
    pub fn doors_open(&self) -> bool {
        self.coins_remaining() == 0
    }

    /// Secret exit doors stay shut until every red coin has been collected.
    pub fn secret_doors_open(&self) -> bool {
        self.red_coins_remaining() == 0
    }

    pub fn is_solid(&self, tile_x: i32, tile_y: i32) -> bool {
        if tile_x < 0 || tile_y < 0 || tile_x >= self.width as i32 || tile_y >= self.height as i32 {
            return false;
        }
        tiles::is_solid(self.tiles[tile_y as usize][tile_x as usize])
    }

    /// Get the tile type at a specific tile position
    pub fn get_tile(&self, tile_x: i32, tile_y: i32) -> u32 {
        if tile_x < 0 || tile_y < 0 || tile_x >= self.width as i32 || tile_y >= self.height as i32 {
            return tiles::EMPTY;
        }
        self.tiles[tile_y as usize][tile_x as usize]
    }

    /// Source rectangle for a 40x40 sprite at the given pixel coordinate in
    /// tilemap.png.
    fn sprite_rect(&self, (x, y): tiles::SpriteXy) -> sdl2::rect::Rect {
        sdl2::rect::Rect::new(x, y, TILE_SIZE as u32, TILE_SIZE as u32)
    }

    /// Pixel coordinate of a coin sprite (gold or red) to draw this frame: the
    /// idle shimmer flashes its two extra sprites at the start of each cycle,
    /// then rests on the base coin graphic for the remainder.
    fn coin_shimmer_sprite(
        &self,
        base_tile: u32,
        shimmer: [tiles::SpriteXy; 2],
    ) -> tiles::SpriteXy {
        if self.coin_timer < COIN_ANIM_FRAME {
            shimmer[0]
        } else if self.coin_timer < COIN_ANIM_FRAME * 2.0 {
            shimmer[1]
        } else {
            tiles::tile_src_xy(base_tile)
        }
    }

    /// Pixel coordinate of a destroying platform's sprite for the given decay
    /// frame (0 = just collided, 1 = final stretch before removal).
    fn platform_destroy_sprite(tile_type: u32, frame: usize) -> tiles::SpriteXy {
        match (tile_type, frame) {
            (tiles::MOVE_UP, 0) => (80, 80),
            (tiles::MOVE_UP, _) => (80, 120),
            (tiles::MOVE_RIGHT, 0) => (120, 80),
            (tiles::MOVE_RIGHT, _) => (120, 120),
            (tiles::MOVE_DOWN, 0) => (160, 80),
            (tiles::MOVE_DOWN, _) => (160, 120),
            (tiles::MOVE_LEFT, 0) => (200, 80),
            (tiles::MOVE_LEFT, _) => (200, 120),
            _ => (0, 0),
        }
    }

    pub fn render(
        &self,
        canvas: &mut WindowCanvas,
        texture: &Texture,
        camera_x: i32,
        camera_y: i32,
    ) {
        // Calculate which tiles are visible (both horizontally and vertically).
        // Prefer `logical_size` over `output_size` so high-DPI 2x scaling still
        // culls against the logical viewport rather than the physical drawable.
        let tile_size = TILE_SIZE as i32;
        let (view_w, view_h) = match canvas.logical_size() {
            (w, h) if w > 0 && h > 0 => (w as i32, h as i32),
            _ => canvas
                .output_size()
                .map(|(w, h)| (w as i32, h as i32))
                .unwrap_or((crate::SCREEN_WIDTH as i32, crate::SCREEN_HEIGHT as i32)),
        };
        let start_col = camera_x.div_euclid(tile_size).max(0) as usize;
        let end_col = ((camera_x + view_w).div_euclid(tile_size) + 1)
            .clamp(0, self.width as i32) as usize;
        let start_row = camera_y.div_euclid(tile_size).max(0) as usize;
        let end_row = ((camera_y + view_h).div_euclid(tile_size) + 1)
            .clamp(0, self.height as i32) as usize;

        // Once all coins of a kind are collected, that door type shows its open
        // sprite: gold coins open the normal doors, red coins the secret ones.
        let doors_open = self.doors_open();
        let secret_doors_open = self.secret_doors_open();
        // Open exit doors are drawn right after the base tile pass so their
        // soft outer halo can spill onto neighbouring tiles (such as the floor
        // beneath the threshold) without being clipped by later tiles in the loop.
        let mut open_exits: Vec<(sdl2::rect::Rect, u32)> = Vec::new();

        for row in start_row..end_row {
            for col in start_col..end_col {
                let tile_id = self.tiles[row][col];
                if tile_id == tiles::EMPTY {
                    continue;
                }

                // The grid stores the closed door tiles; swap in the matching
                // open sprite for rendering once that door type's coins are gone.
                // Normal doors track the gold coins, secret doors the red ones.
                let sprite_id = if tile_id == tiles::EXIT && doors_open {
                    tiles::EXIT_OPEN
                } else if tile_id == tiles::SECRET_EXIT && secret_doors_open {
                    tiles::SECRET_EXIT_OPEN
                } else {
                    tile_id
                };

                let dst_rect = sdl2::rect::Rect::new(
                    (col as i32 * tile_size) - camera_x,
                    (row as i32 * tile_size) - camera_y,
                    TILE_SIZE as u32,
                    TILE_SIZE as u32,
                );

                if sprite_id == tiles::EXIT_OPEN || sprite_id == tiles::SECRET_EXIT_OPEN {
                    open_exits.push((dst_rect, sprite_id));
                    continue;
                }

                if sprite_id == tiles::CAPE {
                    tiles::draw_cape(canvas, dst_rect);
                    continue;
                }

                // Pick the source sprite: coins shimmer through their extra
                // sprites, and a death tile the player just hit shows its
                // angry-face sprite until the level resets on respawn.
                let sprite = if sprite_id == tiles::COIN {
                    self.coin_shimmer_sprite(tiles::COIN, COIN_SHIMMER_SPRITES)
                } else if sprite_id == tiles::RED_COIN {
                    self.coin_shimmer_sprite(tiles::RED_COIN, RED_COIN_SHIMMER_SPRITES)
                } else if sprite_id == tiles::DEATH
                    && self.triggered_death_tiles.contains(&(col, row))
                {
                    DEATH_HIT_SPRITE
                } else {
                    tiles::tile_src_xy(sprite_id)
                };

                let _ = canvas.copy(texture, Some(self.sprite_rect(sprite)), Some(dst_rect));
            }
        }

        if !open_exits.is_empty() {
            self.render_open_exits(canvas, texture, &open_exits);
        }

        // Background decorations draw on top of the base tile grid but beneath
        // the moving platforms (and the player, which the caller draws last).
        // They are render-only, so they are positioned straight from their pixel
        // coordinates without any grid snapping. Foreground decorations are drawn
        // later, by `render_foreground`, after the caller has drawn the player.
        self.render_decorations(canvas, texture, camera_x, camera_y, DecoLayer::Background);

        for platform in &self.moving_platforms {
            let dst_rect = sdl2::rect::Rect::new(
                platform.x as i32 - camera_x,
                platform.y as i32 - camera_y,
                TILE_SIZE as u32,
                TILE_SIZE as u32,
            );

            // A collided platform animates toward destruction, flashing its
            // first decay sprite the moment it collides and the second for the
            // final stretch, telegraphing its imminent removal.
            let sprite = match platform.destroy_timer() {
                Some(timer) => {
                    let frame = if timer <= PLATFORM_DESTROY_DELAY / 2.0 {
                        1
                    } else {
                        0
                    };
                    Self::platform_destroy_sprite(platform.tile_type, frame)
                }
                None => tiles::tile_src_xy(platform.tile_type),
            };

            let _ = canvas.copy(texture, Some(self.sprite_rect(sprite)), Some(dst_rect));
        }

        for (i, block) in self.path_blocks.iter().enumerate() {
            let dst_rect = sdl2::rect::Rect::new(
                block.x as i32 - camera_x,
                block.y as i32 - camera_y,
                TILE_SIZE as u32,
                TILE_SIZE as u32,
            );

            // A moving death block that killed the player shows the same
            // angry-face hit sprite as a static death tile until respawn.
            let sprite = if block.tile_type == tiles::DEATH_PATH_BLOCK
                && self.triggered_death_blocks.contains(&i)
            {
                DEATH_HIT_SPRITE
            } else {
                tiles::tile_src_xy(block.tile_type)
            };

            let _ = canvas.copy(texture, Some(self.sprite_rect(sprite)), Some(dst_rect));
        }

        // Coin sparkles play their frames in sequence at the tile
        // the coin occupied.
        for effect in &self.coin_effects {
            let frame = (effect.timer / COIN_COLLECT_FRAME) as usize;
            let Some(&sprite) = COIN_COLLECT_SPRITES.get(frame) else {
                continue;
            };
            let src_rect = self.sprite_rect(sprite);
            let dst_rect = sdl2::rect::Rect::new(
                (effect.tile_x as i32 * TILE_SIZE as i32) - camera_x,
                (effect.tile_y as i32 * TILE_SIZE as i32) - camera_y,
                TILE_SIZE as u32,
                TILE_SIZE as u32,
            );
            let _ = canvas.copy(texture, Some(src_rect), Some(dst_rect));
        }
    }

    /// Draw the foreground decorations, which sit in front of the player, coins
    /// and moving platforms (hiding whatever passes behind them), plus the
    /// death-touch sparkle, which should flash on top of the dying player. Call
    /// this after the caller has drawn the player, since [`render`](Self::render)
    /// only draws the background-layer decorations.
    pub fn render_foreground(
        &self,
        canvas: &mut WindowCanvas,
        texture: &Texture,
        camera_x: i32,
        camera_y: i32,
    ) {
        self.render_decorations(canvas, texture, camera_x, camera_y, DecoLayer::Foreground);

        // Crisp squares, unevenly spaced around a ring, accelerate inward.
        // Deterministic offsets keep the scatter stable instead of flickering.
        for effect in &self.cape_effects {
            let progress = (effect.timer / CAPE_EFFECT_DURATION).clamp(0.0, 1.0);
            let remaining = 1.0 - progress * progress;
            for i in 0..24 {
                let scatter = ((i * 17 % 11) as f32 - 5.0) / 5.0;
                let angle =
                    std::f32::consts::TAU * i as f32 / 24.0 + scatter * 0.09 + progress * 0.25;
                let radius = (29.0 + scatter * 7.0) * remaining;
                let size = if progress > 0.8 {
                    1
                } else {
                    2 + (i % 2) as u32
                };
                canvas.set_draw_color(if i % 4 == 0 {
                    sdl2::pixels::Color::RGB(255, 210, 140)
                } else {
                    sdl2::pixels::Color::RGB(255, 255, 255)
                });
                let dst = sdl2::rect::Rect::new(
                    (effect.center.x + angle.cos() * radius).round() as i32
                        - camera_x
                        - size as i32 / 2,
                    (effect.center.y + angle.sin() * radius).round() as i32
                        - camera_y
                        - size as i32 / 2,
                    size,
                    size,
                );
                let _ = canvas.fill_rect(dst);
            }
        }

        // Death-touch sparkles flash their two frames (1-2-1-2) centred on the
        // point where the player hit the death tile. Drawn last so the effect
        // appears in front of the player.
        for effect in &self.death_effects {
            let step = (effect.timer / DEATH_TOUCH_FRAME) as usize;
            let Some(&seq) = DEATH_TOUCH_SEQUENCE.get(step) else {
                continue;
            };
            let src_rect = self.sprite_rect(DEATH_TOUCH_SPRITES[seq]);
            let dst_rect = sdl2::rect::Rect::new(
                (effect.center.x - TILE_SIZE / 2.0) as i32 - camera_x,
                (effect.center.y - TILE_SIZE / 2.0) as i32 - camera_y,
                TILE_SIZE as u32,
                TILE_SIZE as u32,
            );
            let _ = canvas.copy(texture, Some(src_rect), Some(dst_rect));
        }
    }

    /// Smooth 0..=1 breathing phase for the soft glow around open exit doors.
    fn exit_glow_pulse(&self) -> f32 {
        0.5 - 0.5 * (self.exit_glow_timer * std::f32::consts::TAU / EXIT_GLOW_PERIOD).cos()
    }

    /// Fill an arched silhouette matching the exit door sprite in tilemap.png
    /// (body x in 6..34, elliptical arch from y=3..11, base at y=40), expanded
    /// outward by `expand` pixels (or inset when negative) and extended below
    /// the threshold by `bottom_pad` pixels with softly rounded bottom corners.
    fn fill_door_arch(
        canvas: &mut WindowCanvas,
        ox: i32,
        oy: i32,
        expand: f32,
        bottom_pad: i32,
        color: Color,
    ) {
        if color.a == 0 {
            return;
        }
        canvas.set_draw_color(color);

        let arch_y = 11i32;
        let rx = 14.0 + expand;
        let ry = 8.0 + expand;
        if rx <= 0.5 || ry <= 0.5 {
            return;
        }

        let top_y = (arch_y as f32 - ry).floor() as i32;
        for ly in top_y..arch_y {
            let dy = (arch_y as f32 - (ly as f32 + 0.5)) / ry;
            if dy >= 1.0 {
                continue;
            }
            let half_w = (rx * (1.0 - dy * dy).sqrt()).round() as i32;
            if half_w > 0 {
                let _ = canvas.fill_rect(sdl2::rect::Rect::new(
                    ox + 20 - half_w,
                    oy + ly,
                    (half_w * 2) as u32,
                    1,
                ));
            }
        }

        let left = (20.0 - rx).round() as i32;
        let right = (20.0 + rx).round() as i32;
        let body_bottom = if bottom_pad > 0 { 40 } else { 40 + bottom_pad };
        if right > left && body_bottom > arch_y {
            let _ = canvas.fill_rect(sdl2::rect::Rect::new(
                ox + left,
                oy + arch_y,
                (right - left) as u32,
                (body_bottom - arch_y) as u32,
            ));
        }

        // Taper the light spilling onto the floor bricks below the threshold so
        // the bottom corners fade softly instead of ending in a hard rectangle.
        if bottom_pad > 0 {
            let corner_radius = expand.max(0.0);
            for i in 0..bottom_pad {
                let t = (i as f32 + 0.5) / bottom_pad as f32;
                let inset = (corner_radius * (1.0 - (1.0 - t * t).sqrt())).round() as i32;
                let row_left = left + inset;
                let row_right = right - inset;
                if row_right > row_left {
                    let _ = canvas.fill_rect(sdl2::rect::Rect::new(
                        ox + row_left,
                        oy + 40 + i,
                        (row_right - row_left) as u32,
                        1,
                    ));
                }
            }
        }
    }

    /// Render open exit doors with a soft, gently pulsing glow: concentric
    /// arched outer halo shells behind the crisp door frame, plus a subtle
    /// matching radiance inside the open doorway.
    fn render_open_exits(
        &self,
        canvas: &mut WindowCanvas,
        texture: &Texture,
        open_exits: &[(sdl2::rect::Rect, u32)],
    ) {
        let pulse = self.exit_glow_pulse();
        // Always softly glowing even at the trough (and in the static editor).
        let strength = 0.65 + 0.35 * pulse;
        let breathe = 1.5 * pulse;
        let prev_blend = canvas.blend_mode();

        struct GlowPalette {
            outer_blend: (u8, u8, u8),
            outer_add: (u8, u8, u8),
            inner_add: (u8, u8, u8),
        }

        let glow_palette = |sprite_id: u32| -> GlowPalette {
            if sprite_id == tiles::SECRET_EXIT_OPEN {
                GlowPalette {
                    outer_blend: (255, 45, 118),
                    outer_add: (255, 65, 138),
                    inner_add: (255, 50, 125),
                }
            } else {
                GlowPalette {
                    outer_blend: (255, 222, 80),
                    outer_add: (255, 228, 105),
                    inner_add: (255, 232, 120),
                }
            }
        };

        // 1. Outer soft halos behind all open doors so neighbouring door frames
        // stay crisp if two doors sit side by side.
        const OUTER_RADII: [f32; 7] = [10.0, 8.5, 7.0, 5.5, 4.0, 2.5, 1.2];
        for &(dst_rect, sprite_id) in open_exits {
            let palette = glow_palette(sprite_id);
            let (br, bg, bb) = palette.outer_blend;
            let (ar, ag, ab) = palette.outer_add;
            let ox = dst_rect.x();
            let oy = dst_rect.y();
            for (i, &rad) in OUTER_RADII.iter().enumerate() {
                let frac = i as f32 / OUTER_RADII.len() as f32;
                let r_eff = rad + breathe * (0.4 + 0.6 * (1.0 - frac));
                let t = (i + 1) as f32 / OUTER_RADII.len() as f32;
                let a_blend = ((5.0 + 8.0 * t) * strength).round().clamp(0.0, 255.0) as u8;
                let a_add = ((7.0 + 12.0 * t) * strength).round().clamp(0.0, 255.0) as u8;
                let bpad = (r_eff * 0.45).round() as i32;

                canvas.set_blend_mode(BlendMode::Blend);
                Self::fill_door_arch(canvas, ox, oy, r_eff, bpad, Color::RGBA(br, bg, bb, a_blend));
                canvas.set_blend_mode(BlendMode::Add);
                Self::fill_door_arch(canvas, ox, oy, r_eff, bpad, Color::RGBA(ar, ag, ab, a_add));
            }
        }

        // 2. Crisp open door sprites on top of the outer halo, followed by a
        // soft inner radiance inside the dark doorway opening.
        const INNER_LAYERS: [(f32, i32, f32); 3] =
            [(-3.0, -2, 13.0), (-4.5, -3, 11.0), (-6.5, -5, 9.0)];
        for &(dst_rect, sprite_id) in open_exits {
            let sprite = tiles::tile_src_xy(sprite_id);
            let _ = canvas.copy(texture, Some(self.sprite_rect(sprite)), Some(dst_rect));

            let (ir, ig, ib) = glow_palette(sprite_id).inner_add;
            let ox = dst_rect.x();
            let oy = dst_rect.y();
            canvas.set_blend_mode(BlendMode::Add);
            for &(expand, bpad, base_alpha) in &INNER_LAYERS {
                let a = (base_alpha * strength).round().clamp(0.0, 255.0) as u8;
                Self::fill_door_arch(canvas, ox, oy, expand, bpad, Color::RGBA(ir, ig, ib, a));
            }
        }

        canvas.set_blend_mode(prev_blend);
    }

    /// Draw every decoration on the given layer at its pixel position.
    fn render_decorations(
        &self,
        canvas: &mut WindowCanvas,
        texture: &Texture,
        camera_x: i32,
        camera_y: i32,
        layer: DecoLayer,
    ) {
        for deco in self.decorations.iter().filter(|d| d.layer == layer) {
            let dst_rect = sdl2::rect::Rect::new(
                deco.x as i32 - camera_x,
                deco.y as i32 - camera_y,
                TILE_SIZE as u32,
                TILE_SIZE as u32,
            );
            let sprite = tiles::sheet_src_xy(deco.sprite);
            let _ = canvas.copy(texture, Some(self.sprite_rect(sprite)), Some(dst_rect));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::LevelData;

    /// Position of the single path block in a test map (it is the only platform).
    fn block_pos(map: &TileMap) -> (f32, f32) {
        let b = map.platforms().next().unwrap();
        (b.x, b.y)
    }

    #[test]
    fn open_path_block_moves_then_reverses() {
        // Horizontal open path from tile (1,1) to (3,1): 80px (0.8s) one way.
        let level = LevelData::parse("block: 1,1 3,1\n\nP.\n11").unwrap();
        let mut map = TileMap::from_level(&level);
        assert_eq!(
            block_pos(&map),
            (TILE_SIZE, TILE_SIZE),
            "starts on first point"
        );

        map.update(0.5); // 50px toward the far end
        assert!((block_pos(&map).0 - (TILE_SIZE + 50.0)).abs() < 0.01);

        // Reaches the far end at 0.8s, then reverses for 0.2s (20px back).
        map.update(0.5);
        assert!((block_pos(&map).0 - (3.0 * TILE_SIZE - 20.0)).abs() < 0.01);
        assert!(
            map.platforms().next().unwrap().vel_x < 0.0,
            "velocity should point back toward the start after reversing"
        );
    }

    #[test]
    fn closed_loop_block_returns_to_start() {
        // A square loop with 80px sides: perimeter 320px = 3.2s at 100px/s.
        let level = LevelData::parse("block: 1,1 3,1 3,3 1,3 loop\n\nP.\n11").unwrap();
        let mut map = TileMap::from_level(&level);
        let start = block_pos(&map);

        map.update(3.2);
        let end = block_pos(&map);
        assert!(
            (end.0 - start.0).abs() < 0.01 && (end.1 - start.1).abs() < 0.01,
            "loop should return to start, got {:?} vs {:?}",
            end,
            start
        );
    }

    #[test]
    fn path_block_resets_to_start() {
        let level = LevelData::parse("block: 1,1 3,1\n\nP.\n11").unwrap();
        let mut map = TileMap::from_level(&level);
        map.update(0.5);
        map.reset();
        assert_eq!(block_pos(&map), (TILE_SIZE, TILE_SIZE));
    }

    #[test]
    fn moving_death_block_follows_path_triggers_effects_and_is_not_solid() {
        let level = LevelData::parse("deathblock: 1,1 3,1\n\nP...\n1111").unwrap();
        let mut map = TileMap::from_level(&level);

        // Moving death blocks are not solid platforms, so platforms() omits them.
        assert_eq!(map.platforms().count(), 0);
        assert_eq!(map.path_blocks().len(), 1);
        assert_eq!(map.path_blocks()[0].tile_type, tiles::DEATH_PATH_BLOCK);
        assert_eq!(
            (map.path_blocks()[0].x, map.path_blocks()[0].y),
            (TILE_SIZE, TILE_SIZE)
        );

        // Advances along the same path speed as normal path blocks.
        map.update(0.5);
        assert!((map.path_blocks()[0].x - (TILE_SIZE + 50.0)).abs() < 0.01);

        // Touching the moving death block triggers both the hit-sprite state and sparkle effect.
        let hit_bounds = Rect::new(
            Vec2d::new(TILE_SIZE + 55.0, TILE_SIZE + 5.0),
            Vec2d::new(16.0, 30.0),
        );
        assert!(map.trigger_death_tiles(&hit_bounds));
        assert!(map.triggered_death_blocks.contains(&0));
        assert_eq!(map.death_effects.len(), 1);

        // Reset restores position and clears triggered state and effects.
        map.reset();
        assert_eq!(
            (map.path_blocks()[0].x, map.path_blocks()[0].y),
            (TILE_SIZE, TILE_SIZE)
        );
        assert!(map.triggered_death_blocks.is_empty());
        assert!(map.death_effects.is_empty());
    }

    #[test]
    fn decorations_are_carried_into_the_tilemap_without_touching_the_grid() {
        let level = LevelData::parse("deco: 40,80 27\n\nP.\n11").unwrap();
        let map = TileMap::from_level(&level);
        assert_eq!(map.decorations, level.decorations);
        // Decorations are render-only: the tile grid is unaffected.
        assert_eq!(map.tiles, vec![vec![0, 0], vec![1, 1]]);
    }

    #[test]
    fn exit_glow_pulse_breathes_smoothly_and_resets() {
        let level = LevelData::parse("exit: 1,0 -> next\n\nPE\n11").unwrap();
        let mut map = TileMap::from_level(&level);
        assert!(map.doors_open());
        assert!(map.exit_glow_pulse().abs() < 1e-4, "starts at trough");

        map.update(EXIT_GLOW_PERIOD / 2.0);
        assert!(
            (map.exit_glow_pulse() - 1.0).abs() < 1e-4,
            "reaches peak at half period"
        );

        map.update(EXIT_GLOW_PERIOD / 2.0);
        assert!(
            map.exit_glow_pulse().abs() < 1e-4,
            "returns to trough after one full period"
        );

        map.update(EXIT_GLOW_PERIOD / 4.0);
        assert!(map.exit_glow_pulse() > 0.4);
        map.reset();
        assert!(map.exit_glow_pulse().abs() < 1e-4, "reset zeroes glow clock");
    }
}
