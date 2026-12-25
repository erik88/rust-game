use crate::geometry::vec2d::Vec2d;
use crate::input::InputState;
use crate::level::{self, LevelData};
use crate::player::Player;
use crate::tilemap::{CollectibleCounts, TileMap};
use crate::tiles::{self, TILE_SIZE, TilePos};
use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};
use std::collections::{HashMap, HashSet};

/// Recorded completion time for a single cleared level.
#[derive(Clone, Debug, PartialEq)]
pub struct LevelTime {
    pub name: String,
    pub seconds: f32,
}

/// Summary of collectibles picked up and elapsed times for the run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunSummary {
    pub picked: CollectibleCounts,
    pub total: CollectibleCounts,
    pub level_times: Vec<LevelTime>,
    pub total_time: f32,
}

pub enum OnDeath {
    Respawn,
    Stop,
}

// How far below a door's base the player's feet may sit and still enter it.
// Just enough to absorb the ~1px gap the collision resolver leaves between the
// feet and the ground the door rests on; anything more (poking into the door
// from below) is rejected.
const EXIT_FEET_TOLERANCE: f32 = 4.0;

// Exponential smoothing rate (per second) for vertical camera transitions when
// `camera_lock_bottom` is enabled, and the threshold below which it snaps to
// the exact target.
const CAMERA_Y_SMOOTH_SPEED: f32 = 10.0;
const CAMERA_Y_SNAP_EPSILON: f32 = 0.5;

/// An open exit door the player is touching: where his bounding box should
/// ease to (centred on the door, feet on its base) and which door it is.
struct ExitTarget {
    /// Pixel position the player's top-left corner eases to.
    pos: Vec2d,
    /// Grid position of the door tile, for looking up its destination.
    door: TilePos,
    /// Whether this door is a secret exit ([`tiles::SECRET_EXIT`]).
    secret: bool,
}

/// Core game engine - handles game state and logic independent of rendering
pub struct GameEngine {
    player: Player,
    tilemap: TileMap,
    on_death: OnDeath,
    stopped: bool,
    completed: bool,
    levels: Vec<LevelData>,
    /// Map from each level's `id` to its index in `levels`, so an exit door can
    /// route to its destination by name.
    level_index: HashMap<String, usize>,
    start_level: usize,
    current_level: usize,
    /// Collectibles committed on each cleared level (indexed by level index).
    collected_per_level: Vec<CollectibleCounts>,
    /// Distinct secret exit doors entered during this run: `(level_index, door_tile)`.
    used_secret_exits: HashSet<(usize, TilePos)>,
    /// Total collectibles across all loaded levels (or the single level in
    /// single-level mode).
    total_collectibles: CollectibleCounts,
    /// Elapsed gameplay time (in seconds) on the current level.
    level_time: f32,
    /// Saved completion time for each cleared level, in play order.
    level_times: Vec<LevelTime>,
    /// Destination id of the door the player is currently entering, captured
    /// when the exit animation starts and consumed when it finishes.
    pending_dest: Option<String>,
    /// Grid position of the secret exit door currently being entered, if any.
    pending_secret_door: Option<TilePos>,
    /// Whether the current level keeps the camera Y-locked to the bottom of the
    /// level until the player moves above that bottom viewport area.
    camera_lock_bottom: bool,
    /// Current vertical camera position in pixels (smoothed when
    /// `camera_lock_bottom` is enabled).
    camera_y: f32,
}

impl GameEngine {
    /// Create a game engine with a single, externally constructed level.
    /// Completing this level restarts it.
    pub fn new_with(player: Player, tilemap: TileMap, on_death: OnDeath) -> Self {
        let total_collectibles = tilemap.initial_collectibles();
        let mut engine = Self {
            player,
            tilemap,
            on_death,
            stopped: false,
            completed: false,
            levels: Vec::new(),
            level_index: HashMap::new(),
            start_level: 0,
            current_level: 0,
            collected_per_level: vec![CollectibleCounts::default()],
            used_secret_exits: HashSet::new(),
            total_collectibles,
            level_time: 0.0,
            level_times: Vec::new(),
            pending_dest: None,
            pending_secret_door: None,
            camera_lock_bottom: false,
            camera_y: 0.0,
        };
        engine.snap_camera_y();
        engine
    }

    /// Create a game engine over a set of levels. Progression is driven entirely
    /// by each exit door's destination (see [`LevelData::exits`]); the order the
    /// levels are passed in only decides which one is played first.
    pub fn from_levels(levels: Vec<LevelData>, on_death: OnDeath) -> Result<Self, String> {
        Self::from_levels_at(levels, 0, on_death)
    }

    pub fn from_levels_at(
        levels: Vec<LevelData>,
        start: usize,
        on_death: OnDeath,
    ) -> Result<Self, String> {
        let start = start.min(levels.len().saturating_sub(1));
        let first = levels.get(start).ok_or("no levels given")?;
        let mut total_collectibles = CollectibleCounts::default();
        for level in &levels {
            let counts = CollectibleCounts::from_grid(&level.tiles);
            total_collectibles.gold_coins += counts.gold_coins;
            total_collectibles.secret_exits += counts.secret_exits;
            total_collectibles.capes += counts.capes;
        }
        let mut engine = Self::new_with(
            Player::new(first.spawn.0, first.spawn.1),
            TileMap::from_level(first),
            on_death,
        );
        engine.camera_lock_bottom = first.camera_lock_bottom;
        engine.snap_camera_y();
        engine.collected_per_level = vec![CollectibleCounts::default(); levels.len()];
        engine.total_collectibles = total_collectibles;
        engine.levels = levels;
        engine.level_index = engine
            .levels
            .iter()
            .enumerate()
            .map(|(i, l)| (l.id.clone(), i))
            .collect();
        engine.start_level = start;
        engine.current_level = start;
        Ok(engine)
    }

    /// Run one game frame with the given input and delta time
    pub fn step(&mut self, input: &InputState, delta_time: f32) {
        if self.stopped || self.completed {
            return;
        }

        // If the player is mid-death-animation, advance it and wait for it to finish
        if self.player.is_dead() {
            let anim_done = self.player.update_death_animation(delta_time);
            // The world is frozen during death, but the death-touch sparkle still
            // needs to animate.
            self.tilemap.update_death_effects(delta_time);
            if anim_done {
                match self.on_death {
                    OnDeath::Stop => self.stopped = true,
                    OnDeath::Respawn => {
                        self.player.reset();
                        self.tilemap.reset();
                        self.snap_camera_y();
                    }
                }
            }
            return;
        }

        // While the exit animation plays the world is frozen; only the player's
        // walk-into-the-door animation advances. The next level loads once it
        // finishes.
        if self.player.is_exiting() {
            if self.player.update_exit_animation(delta_time) {
                self.advance_level();
            }
            return;
        }

        // Advance the current level's timer during active play.
        self.level_time += delta_time;

        // Update tilemap (for disappearing tiles and moving platforms)
        self.tilemap.update(delta_time);

        // Eject player if a tile that just became solid (e.g. periodic tile
        // flipping ghost → solid) is now slightly overlapping them
        self.player.try_unstick(&self.tilemap);

        // Update player
        self.player.update(input, &mut self.tilemap, delta_time);
        self.update_camera_y(delta_time);

        // Pick up any coins the player is overlapping; the exit stays shut
        // until they are all gone.
        self.tilemap.collect_coins(&self.player.bounding_rect());
        if self.tilemap.collect_cape(&self.player.bounding_rect()) {
            self.player.equip_cape();
        }

        // Check if player fell off the screen or touched deadly tile and reset
        // if needed. Touching a death tile marks it so it shows its hit sprite
        // until the player revives. The margin keeps a player standing with one
        // foot on solid ground from triggering an adjacent death tile.
        let death_bounds = self.player.bounding_rect().shrink(2.0);
        if self.fallen_outside_playable_area(&self.player)
            || self.tilemap.trigger_death_tiles(&death_bounds)
        {
            self.player.kill();
            return;
        }

        // Check if player reached an open exit tile - start the exit animation.
        // A closed door (its coins still uncollected) is skipped by exit_target.
        if let Some(target) = self.exit_target() {
            self.pending_dest = self.dest_for_door(target.door);
            self.pending_secret_door = target.secret.then_some(target.door);
            self.player.start_exit(target.pos.x, target.pos.y);
        }
    }

    /// The destination level id of the exit door at the given grid position, if
    /// the current level declares one for it.
    fn dest_for_door(&self, tile: TilePos) -> Option<String> {
        self.levels
            .get(self.current_level)
            .and_then(|level| level.exits.iter().find(|e| e.tile == tile))
            .map(|e| e.dest.clone())
    }

    /// If the player is touching an open exit door, the target he should ease
    /// to so he is centred horizontally on the door with his feet resting on
    /// its base, together with that door's grid coordinates.
    fn exit_target(&self) -> Option<ExitTarget> {
        // Same margin as `is_player_touching_tile_of_type`, so a player merely
        // grazing an adjacent door doesn't trigger the exit.
        let player_bounds = self.player.bounding_rect().shrink(2.0);
        let feet = self.player.y + self.player.height as f32;
        // Normal doors open on the gold coins, secret doors on the red ones; a
        // door whose coins are still uncollected is not enterable.
        let door_types = [
            (tiles::EXIT, self.tilemap.doors_open()),
            (tiles::SECRET_EXIT, self.tilemap.secret_doors_open()),
        ];
        for (door_type, open) in door_types {
            if !open {
                continue;
            }
            for tile in self.tilemap.tiles_of_type(door_type) {
                let rect = tile.get_bounding_rect();
                let door_base = rect.position.y + rect.size.y;
                // Only enter when the feet are level with the door's base or
                // above it; poking into the door from below cannot enter.
                if player_bounds.intersects(&rect) && feet <= door_base + EXIT_FEET_TOLERANCE {
                    return Some(ExitTarget {
                        pos: Vec2d::new(
                            rect.position.x + (TILE_SIZE - self.player.width as f32) / 2.0,
                            rect.position.y + TILE_SIZE - self.player.height as f32,
                        ),
                        door: (tile.x, tile.y),
                        secret: door_type == tiles::SECRET_EXIT,
                    });
                }
            }
        }
        None
    }

    /// Index of the level currently being played
    pub fn current_level(&self) -> usize {
        self.current_level
    }

    /// Name of the level currently being played, if any (empty in single-level mode)
    pub fn current_level_name(&self) -> Option<&str> {
        self.levels.get(self.current_level).map(|l| l.name.as_str())
    }

    /// True while the player is playing the exit animation, before the next
    /// level loads
    pub fn is_transitioning(&self) -> bool {
        self.player.is_exiting()
    }

    /// True once the game has ended (the player died with [`OnDeath::Stop`])
    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// True once the player has cleared a level through an `end` exit door.
    pub fn is_completed(&self) -> bool {
        self.completed
    }

    /// Elapsed gameplay time in seconds on the current level.
    pub fn level_time(&self) -> f32 {
        self.level_time
    }

    /// Collectibles picked up so far (including the active level attempt) versus
    /// the total available across all loaded levels, plus saved level times.
    pub fn run_summary(&self) -> RunSummary {
        let mut picked = CollectibleCounts::default();
        let active = self.tilemap.collected_counts();
        for (i, counts) in self.collected_per_level.iter().enumerate() {
            let level_counts = if !self.completed && i == self.current_level {
                CollectibleCounts {
                    gold_coins: counts.gold_coins.max(active.gold_coins),
                    secret_exits: 0,
                    capes: counts.capes.max(active.capes),
                }
            } else {
                *counts
            };
            picked.gold_coins += level_counts.gold_coins;
            picked.capes += level_counts.capes;
        }
        picked.secret_exits = self.used_secret_exits.len();
        let saved_time: f32 = self.level_times.iter().map(|t| t.seconds).sum();
        let total_time = if self.completed {
            saved_time
        } else {
            saved_time + self.level_time
        };
        RunSummary {
            picked,
            total: self.total_collectibles,
            level_times: self.level_times.clone(),
            total_time,
        }
    }

    /// Restart the run from the starting level, resetting all collectible
    /// counts, saved level times, and clearing the completed state.
    pub fn restart(&mut self) {
        self.completed = false;
        self.stopped = false;
        self.pending_dest = None;
        self.pending_secret_door = None;
        self.level_time = 0.0;
        self.level_times.clear();
        self.used_secret_exits.clear();
        for counts in &mut self.collected_per_level {
            *counts = CollectibleCounts::default();
        }
        if let Some(level) = self.levels.get(self.start_level) {
            self.current_level = self.start_level;
            self.player = Player::new(level.spawn.0, level.spawn.1);
            self.tilemap = TileMap::from_level(level);
            self.camera_lock_bottom = level.camera_lock_bottom;
        } else {
            self.player.reset();
            self.tilemap.reset();
        }
        self.snap_camera_y();
    }

    fn current_level_label(&self) -> String {
        if let Some(level) = self.levels.get(self.current_level) {
            if !level.name.is_empty() {
                return level.name.clone();
            }
            if !level.id.is_empty() {
                return level.id.clone();
            }
        }
        format!("Level {}", self.current_level + 1)
    }

    fn commit_current_level_collectibles(&mut self) {
        let collected = self.tilemap.collected_counts();
        if let Some(slot) = self.collected_per_level.get_mut(self.current_level) {
            slot.gold_coins = slot.gold_coins.max(collected.gold_coins);
            slot.capes = slot.capes.max(collected.capes);
        }
        if let Some(door) = self.pending_secret_door.take() {
            self.used_secret_exits.insert((self.current_level, door));
        }
    }

    fn advance_level(&mut self) {
        self.commit_current_level_collectibles();
        self.level_times.push(LevelTime {
            name: self.current_level_label(),
            seconds: self.level_time,
        });

        let dest = self.pending_dest.take();
        if dest.as_deref() == Some(level::END_DEST) {
            self.completed = true;
            return;
        }

        self.level_time = 0.0;

        // Route to the level the entered door points at. With no resolvable
        // destination (single-level mode, or a door whose target isn't in this
        // set) the level simply restarts.
        let next = dest.and_then(|d| self.level_index.get(&d).copied());
        match next {
            Some(index) => {
                self.current_level = index;
                let level = &self.levels[index];
                self.player = Player::new(level.spawn.0, level.spawn.1);
                self.tilemap = TileMap::from_level(level);
                self.camera_lock_bottom = level.camera_lock_bottom;
                self.snap_camera_y();
            }
            None => {
                self.player.reset();
                self.tilemap.reset();
                self.snap_camera_y();
            }
        }
    }

    pub fn fallen_outside_playable_area(&self, p: &Player) -> bool {
        // Player is dead if they fall below the level's bottom edge
        let level_height = self.tilemap.height as f32 * TILE_SIZE;
        p.y > level_height + 100.0
    }

    /// Get read-only reference to player
    pub fn player(&self) -> &Player {
        &self.player
    }

    /// Get mutable reference to player (for setup/testing)
    pub fn player_mut(&mut self) -> &mut Player {
        &mut self.player
    }

    /// Get read-only reference to tilemap
    pub fn tilemap(&self) -> &TileMap {
        &self.tilemap
    }

    /// Get mutable reference to tilemap (for setup/testing)
    pub fn tilemap_mut(&mut self) -> &mut TileMap {
        &mut self.tilemap
    }

    /// Check if player is on ground (convenience helper for tests)
    pub fn is_player_on_ground(&self) -> bool {
        self.player.on_ground
    }

    /// Maximum `(camera_x, camera_y)` offsets allowed by the current level bounds.
    fn max_camera(&self) -> (f32, f32) {
        let level_width = self.tilemap.width as f32 * TILE_SIZE;
        let level_height = self.tilemap.height as f32 * TILE_SIZE;
        (
            (level_width - SCREEN_WIDTH as f32).max(0.0),
            (level_height - SCREEN_HEIGHT as f32).max(0.0),
        )
    }

    /// Desired vertical camera offset for the player's current position.
    /// When `camera_lock_bottom` is enabled, the camera stays at `max_camera_y`
    /// while the player is inside the bottom viewport (`player.y >= max_camera_y`),
    /// and switches to normal centered tracking once the player moves above it.
    fn target_camera_y(&self) -> f32 {
        let (_, max_y) = self.max_camera();
        if self.camera_lock_bottom && self.player.y >= max_y {
            max_y
        } else {
            (self.player.y - SCREEN_HEIGHT as f32 / 2.0).clamp(0.0, max_y)
        }
    }

    /// Immediately align `camera_y` with its target (used on level load and respawn).
    fn snap_camera_y(&mut self) {
        self.camera_y = self.target_camera_y();
    }

    /// Advance `camera_y` toward its target, easing smoothly when `camera_lock_bottom`
    /// is active so locking/unlocking never causes an abrupt jump.
    fn update_camera_y(&mut self, delta_time: f32) {
        let target = self.target_camera_y();
        if !self.camera_lock_bottom {
            self.camera_y = target;
            return;
        }
        let diff = target - self.camera_y;
        if diff.abs() < CAMERA_Y_SNAP_EPSILON {
            self.camera_y = target;
        } else {
            let factor = 1.0 - (-CAMERA_Y_SMOOTH_SPEED * delta_time).exp();
            self.camera_y += diff * factor;
        }
    }

    /// Current `(camera_x, camera_y)` in pixels, clamped to the level bounds.
    pub fn camera_position(&self) -> (i32, i32) {
        let (max_x, max_y) = self.max_camera();
        let camera_x = (self.player.x as i32 - SCREEN_WIDTH as i32 / 2).clamp(0, max_x as i32);
        let camera_y = if self.camera_lock_bottom {
            (self.camera_y.round() as i32).clamp(0, max_y as i32)
        } else {
            (self.player.y as i32 - SCREEN_HEIGHT as i32 / 2).clamp(0, max_y as i32)
        };
        (camera_x, camera_y)
    }
}
