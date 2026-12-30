//! The editor's state and its discrete actions: the [`Editor`] struct bundling
//! all loop-persistent state, the [`UICommand`] every keyboard shortcut and
//! toolbar button maps to, and the level [`Document`]s being edited.

use sdl2::keyboard::Keycode;
use sdl2::mouse::MouseButton;
use sdl2::render::WindowCanvas;
use std::collections::HashSet;
use std::path::PathBuf;

use rustgame::level::{DecoLayer, Edge, LevelData};
use rustgame::player::Player;
use rustgame::tilemap::TileMap;
use rustgame::tiles::{self, TILE_SIZE, TilePos};

use crate::layout::PAN_SPEED;
use crate::layout::{
    BLOCK_BTN, CAM_LOCK_BTN, DECO_BTN, EXIT_BTN, HUD_TOP, LEVELS_BTN, MAX_OVERLAY_ROWS, NORMAL_BTN,
    PATH_DEADLY_BTN, PATH_DEL_BTN, PATH_LOOP_BTN, PATH_NEW_BTN, PLAY_BTN, RESIZE_BOT_BTN,
    RESIZE_LEFT_BTN, RESIZE_RIGHT_BTN, RESIZE_TOP_BTN, SELECT_BTN, TILE_AREA_TOP, TITLE_BTN,
    TOP_BAR_HEIGHT, VIEW_WIDTH, cursor_tile, cursor_tile_i, exit_dest_btn, in_deco_picker,
    in_overlay, in_title_dialog, overlay_move_buttons, overlay_row_at, palette_slot_at,
    picker_sprite_at,
};
use crate::path_edit::{self, Drag, toggle_deadly, toggle_loop};
use crate::reorder::{group_index_for, level_groups, move_group};
use crate::select::{SelectDrag, Selection, clamp_move_target, move_selection};
use crate::tools::{Tool, apply_tool, erase_deco, is_door, layer_name, place_deco, reconcile_exit};

/// Which editing mode the editor is in. Exactly one is active at a time;
/// [`Mode::Normal`] and [`Mode::Exit`] display tool palettes in the bottom bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Paint normal tiles from the bottom palette.
    Normal,
    /// Edit path-block control points.
    Path,
    /// Place render-only decorations.
    Deco,
    /// Paint doors/coins, select exit doors and set where each one leads.
    Exit,
    /// Select a rectangular block of tiles and drag it to move or copy it.
    Select,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Normal => "Normal (tiles)",
            Mode::Path => "Path blocks",
            Mode::Deco => "Decorations",
            Mode::Exit => "Exit doors",
            Mode::Select => "Select (region)",
        }
    }
}

/// The full-list level overlay, and what a click on one of its rows does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    /// Browsing levels: clicking a row switches to that level.
    Jump,
    /// Choosing where the selected exit door leads: clicking a row sets its
    /// destination and closes the overlay.
    PickDest,
}

/// A level being edited, paired with the file it came from.
pub struct Document {
    pub path: PathBuf,
    pub level: LevelData,
    pub modified: bool,
}

/// Camera-panning and modifier keys currently held. Tracked by individual
/// keycode so releasing one alias (e.g. `A` while `Left` is held, or `LCtrl`
/// while `RCtrl` is held) never clears the action prematurely, and grouped so
/// all held keys can be cleared after launching the game.
#[derive(Default)]
pub struct Pan {
    keys: HashSet<Keycode>,
}

impl Pan {
    pub fn press(&mut self, key: Keycode) {
        self.keys.insert(key);
    }

    pub fn release(&mut self, key: Keycode) {
        self.keys.remove(&key);
    }

    pub fn left(&self) -> bool {
        self.keys.contains(&Keycode::Left) || self.keys.contains(&Keycode::A)
    }

    pub fn right(&self) -> bool {
        self.keys.contains(&Keycode::Right) || self.keys.contains(&Keycode::D)
    }

    pub fn up(&self) -> bool {
        self.keys.contains(&Keycode::Up) || self.keys.contains(&Keycode::W)
    }

    pub fn down(&self) -> bool {
        self.keys.contains(&Keycode::Down) || self.keys.contains(&Keycode::S)
    }

    pub fn ctrl(&self) -> bool {
        self.keys.contains(&Keycode::LCtrl) || self.keys.contains(&Keycode::RCtrl)
    }

    pub fn clear(&mut self) {
        self.keys.clear();
    }
}

/// A discrete editor action that can be triggered from more than one input: a
/// toolbar/menu button click and/or a keyboard shortcut. Both input paths map
/// their event to a `UICommand` and run it through [`Editor::execute`], so each
/// action's behaviour lives in exactly one place instead of being duplicated
/// between the key and mouse handlers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UICommand {
    /// Move to the previous / next level (wrapping).
    PrevLevel,
    NextLevel,
    /// Switch to a specific mode (F1/F2/F4/F5 and their toolbar buttons).
    SetMode(Mode),
    /// Deco button / F3: enter deco mode on background, then toggle background <-> foreground.
    CycleDecoMode,
    /// Grow (or, when `shrink`, shrink) the canvas at one edge.
    Resize { edge: Edge, shrink: bool },
    /// Arm a fresh path block (the next level click places its first point).
    NewBlock,
    /// Toggle the active block between an open path and a closed loop.
    ToggleLoop,
    /// Toggle the active path block between solid and moving death block.
    ToggleDeadly,
    /// Remove the active path block.
    DeleteBlock,
    /// Cycle which path block is active.
    CycleBlock,
    /// Erase every tile in the current Select-mode selection.
    EraseSelection,
    /// Toggle the grid overlay.
    ToggleGrid,
    /// Toggle keeping the in-game camera Y-locked to the bottom of the level.
    ToggleCameraLockBottom,
    /// Open the modal prompt to edit the current level's title (`name:`).
    EditTitle,
    /// Open the full-list level browser overlay (click a row to jump).
    OpenLevels,
    /// Close any open overlay.
    CloseOverlay,
    /// Scroll the camera back to the level's origin.
    Home,
    /// Save the current level to its file.
    Save,
    /// Launch the game on the current level.
    Play,
    /// Quit the editor (requires confirmation when unsaved edits exist).
    Quit,
}

/// All loop-persistent editor state. Bundling it here lets [`Editor::execute`]
/// run a [`UICommand`] no matter which input triggered it; the SDL canvas and
/// textures stay outside, owned by `main`.
pub struct Editor {
    pub docs: Vec<Document>,
    pub palette: Vec<Tool>,
    /// Exit-mode tool palette: the exit doors (normal / secret) and the coins
    /// that gate them, painted from the bottom bar while in [`Mode::Exit`].
    pub exit_palette: Vec<Tool>,
    pub current: usize,
    pub camera_x: f32,
    pub camera_y: f32,
    pub selected: usize,
    /// Selected slot into [`Editor::exit_palette`] (the Exit-mode tool).
    pub exit_tool: usize,
    pub show_grid: bool,
    pub pan: Pan,
    pub mouse: (i32, i32),
    /// The active editing mode (normal / path / decorations / exit / select).
    pub mode: Mode,
    /// Path-block editing state (used while in `Mode::Path`).
    pub active_block: Option<usize>,
    /// The point or edge currently being dragged within the active block.
    pub dragging: Option<Drag>,
    /// When set, the next left-click starts a fresh block instead of appending.
    pub start_new: bool,
    /// Which sprite-sheet index the next decoration placement uses, and which
    /// layer it lands on (while in `Mode::Deco`).
    pub deco_sprite: u32,
    pub deco_layer: DecoLayer,
    /// The exit door currently selected for editing (grid coords), in `Mode::Exit`.
    pub selected_door: Option<TilePos>,
    /// The current rectangular tile selection, in `Mode::Select`.
    pub selection: Option<Selection>,
    /// The in-progress selection drag (rubber-band or move/copy), in `Mode::Select`.
    pub select_drag: Option<SelectDrag>,
    /// The open full-list level overlay, if any (level browser / destination picker).
    pub overlay: Option<Overlay>,
    /// Top visible row index when the level overlay scrolls.
    pub overlay_scroll: usize,
    /// Draft title text while the level-title edit dialog is open.
    pub editing_title: Option<String>,
    /// Rendered view of the current level, rebuilt from it whenever `dirty`.
    pub tilemap: TileMap,
    pub player: Player,
    pub dirty: bool,
    /// A pending level switch, applied once per frame after event handling so
    /// the index never changes mid-iteration.
    pub switch_to: Option<usize>,
    /// Set after a first Esc/Q press when unsaved edits exist; a second press
    /// confirms quitting without saving.
    pub quit_confirm: bool,
    /// Set by [`UICommand::Quit`] (or window close); breaks the main loop.
    pub quit: bool,
    /// Set whenever the window title needs refreshing (level/mode/tool/modified
    /// state changed); `main` re-applies it once per frame.
    pub retitle: bool,
}

impl Editor {
    pub fn new(docs: Vec<Document>, palette: Vec<Tool>, exit_palette: Vec<Tool>) -> Self {
        let tilemap = TileMap::from_level(&docs[0].level);
        let player = spawn_player(&docs[0].level);
        Editor {
            docs,
            palette,
            exit_palette,
            current: 0,
            camera_x: 0.0,
            camera_y: 0.0,
            selected: 2,
            // Default to the normal exit door (slot 1, after Erase).
            exit_tool: 1,
            show_grid: true,
            pan: Pan::default(),
            mouse: (0, 0),
            mode: Mode::Normal,
            active_block: None,
            dragging: None,
            start_new: false,
            deco_sprite: 1,
            deco_layer: DecoLayer::Background,
            selected_door: None,
            selection: None,
            select_drag: None,
            overlay: None,
            overlay_scroll: 0,
            editing_title: None,
            tilemap,
            player,
            dirty: false,
            switch_to: None,
            quit_confirm: false,
            quit: false,
            retitle: false,
        }
    }

    /// True if any open document has unsaved edits.
    pub fn has_unsaved(&self) -> bool {
        self.docs.iter().any(|d| d.modified)
    }

    /// True while the level-title edit dialog is open.
    pub fn is_editing_title(&self) -> bool {
        self.editing_title.is_some()
    }

    /// Append printable ASCII characters to the in-progress level title.
    pub fn title_push_str(&mut self, text: &str) {
        const MAX_TITLE_LEN: usize = 60;
        let Some(draft) = self.editing_title.as_mut() else {
            return;
        };
        for ch in text.chars() {
            if draft.len() >= MAX_TITLE_LEN {
                break;
            }
            if (' '..='~').contains(&ch) {
                draft.push(ch);
            }
        }
    }

    /// Delete the last character from the in-progress level title.
    pub fn title_backspace(&mut self) {
        if let Some(draft) = self.editing_title.as_mut() {
            draft.pop();
        }
    }

    /// Clear the in-progress level title buffer.
    pub fn title_clear(&mut self) {
        if let Some(draft) = self.editing_title.as_mut() {
            draft.clear();
        }
    }

    /// Commit the edited title to the current level and close the dialog.
    pub fn confirm_title(&mut self) {
        let Some(draft) = self.editing_title.take() else {
            return;
        };
        let trimmed = draft.trim().to_string();
        let doc = &mut self.docs[self.current];
        if doc.level.name != trimmed {
            doc.level.name = trimmed;
            doc.modified = true;
            self.retitle = true;
        }
    }

    /// Discard the in-progress title edit and close the dialog.
    pub fn cancel_title(&mut self) {
        self.editing_title = None;
    }

    /// Dismiss any pending unsaved-quit confirmation prompt.
    pub fn clear_quit_confirm(&mut self) {
        if self.quit_confirm {
            self.quit_confirm = false;
            self.retitle = true;
        }
    }

    fn overlay_row_count(&self, overlay: Overlay) -> usize {
        self.docs.len() + usize::from(overlay == Overlay::PickDest)
    }

    /// Open the level list overlay, scrolling it so the current level is visible.
    pub fn open_overlay(&mut self, overlay: Overlay) {
        self.overlay = Some(overlay);
        let max_scroll = self.overlay_row_count(overlay).saturating_sub(MAX_OVERLAY_ROWS);
        if self.current < self.overlay_scroll {
            self.overlay_scroll = self.current;
        } else if self.current >= self.overlay_scroll + MAX_OVERLAY_ROWS {
            self.overlay_scroll = (self.current + 1 - MAX_OVERLAY_ROWS).min(max_scroll);
        } else {
            self.overlay_scroll = self.overlay_scroll.min(max_scroll);
        }
    }

    /// Scroll the level-browser overlay by `delta` rows (positive scrolls down).
    pub fn scroll_overlay(&mut self, delta: i32) {
        let count = self
            .overlay
            .map_or(self.docs.len(), |o| self.overlay_row_count(o));
        let max_scroll = count.saturating_sub(MAX_OVERLAY_ROWS);
        let next = (self.overlay_scroll as isize + delta as isize).clamp(0, max_scroll as isize);
        self.overlay_scroll = next as usize;
    }

    /// Re-order the level group at `group_idx` up (`-1`) or down (`+1`),
    /// updating IDs, filenames, and exit routing on disk, and keeping
    /// `self.current` pointed at the same level.
    pub fn move_level_group(&mut self, group_idx: usize, delta: isize) {
        match move_group(&mut self.docs, self.current, group_idx, delta, true) {
            Ok(Some(new_current)) => {
                self.current = new_current;
                self.retitle = true;
                // Keep the moved/current row visible in the overlay.
                if let Some(overlay) = self.overlay {
                    let max_scroll = self
                        .overlay_row_count(overlay)
                        .saturating_sub(MAX_OVERLAY_ROWS);
                    if self.current < self.overlay_scroll {
                        self.overlay_scroll = self.current;
                    } else if self.current >= self.overlay_scroll + MAX_OVERLAY_ROWS {
                        self.overlay_scroll =
                            (self.current + 1 - MAX_OVERLAY_ROWS).min(max_scroll);
                    }
                }
            }
            Ok(None) => {}
            Err(e) => eprintln!("Failed to reorder levels: {e}"),
        }
    }

    /// Move the currently active level's group up (`-1`) or down (`+1`).
    pub fn move_current_level(&mut self, delta: isize) {
        let groups = level_groups(&self.docs);
        if let Some(g_idx) = group_index_for(&groups, self.current) {
            self.move_level_group(g_idx, delta);
        }
    }

    /// Run a single [`UICommand`]. This is the one place each action's effect
    /// is defined; the keyboard and mouse handlers only translate input into a
    /// command and call here.
    pub fn execute(&mut self, cmd: UICommand) {
        if cmd != UICommand::Quit {
            self.clear_quit_confirm();
        }
        match cmd {
            UICommand::PrevLevel => self.switch_level(-1),
            UICommand::NextLevel => self.switch_level(1),
            UICommand::SetMode(mode) => self.set_mode(mode),
            UICommand::CycleDecoMode => {
                // Background and foreground are two separate deco modes on one
                // button / F3 shortcut: entering deco mode always starts on
                // background, and further presses toggle background <-> foreground.
                if self.mode != Mode::Deco {
                    self.deco_layer = DecoLayer::Background;
                } else if self.deco_layer == DecoLayer::Background {
                    self.deco_layer = DecoLayer::Foreground;
                } else {
                    self.deco_layer = DecoLayer::Background;
                }
                self.set_mode(Mode::Deco);
                println!("Deco layer: {}", layer_name(self.deco_layer));
            }
            UICommand::Resize { edge, shrink } => {
                let changed = if shrink {
                    self.docs[self.current].level.shrink(edge)
                } else {
                    self.docs[self.current].level.grow(edge);
                    true
                };
                if changed {
                    // Resizing shifts/drops grid coordinates, so drop transient
                    // coordinate-based selections and re-check active_block.
                    self.selection = None;
                    self.select_drag = None;
                    self.selected_door = None;
                    self.dragging = None;
                    let block_count = self.docs[self.current].level.path_blocks.len();
                    if self.active_block.is_some_and(|b| b >= block_count) {
                        self.active_block = None;
                    }
                    self.mark_changed();
                }
            }
            UICommand::NewBlock => {
                // Arm a fresh block; the next level click places its first point.
                self.start_new = true;
                self.active_block = None;
                self.dragging = None;
            }
            UICommand::ToggleLoop => {
                if toggle_loop(&mut self.docs[self.current].level, self.active_block) {
                    self.mark_changed();
                }
            }
            UICommand::ToggleDeadly => {
                if toggle_deadly(&mut self.docs[self.current].level, self.active_block) {
                    self.mark_changed();
                }
            }
            UICommand::DeleteBlock => {
                if let Some(b) = self.active_block {
                    self.docs[self.current].level.path_blocks.remove(b);
                    self.active_block = None;
                    self.dragging = None;
                    self.mark_changed();
                }
            }
            UICommand::CycleBlock => {
                let n = self.docs[self.current].level.path_blocks.len();
                self.active_block = (n > 0).then(|| self.active_block.map_or(0, |b| (b + 1) % n));
                self.dragging = None;
            }
            UICommand::EraseSelection => {
                if let Some(sel) = self.selection {
                    let dest = self.default_exit_dest();
                    let level = &mut self.docs[self.current].level;
                    for ty in sel.min.1..=sel.max.1 {
                        for tx in sel.min.0..=sel.max.0 {
                            level.tiles[ty][tx] = tiles::EMPTY;
                            reconcile_exit(level, (tx, ty), &dest);
                        }
                    }
                    self.mark_changed();
                }
            }
            UICommand::ToggleGrid => self.show_grid = !self.show_grid,
            UICommand::ToggleCameraLockBottom => {
                let level = &mut self.docs[self.current].level;
                level.camera_lock_bottom = !level.camera_lock_bottom;
                println!(
                    "Camera bottom Y-lock: {}",
                    if level.camera_lock_bottom { "ON" } else { "OFF" }
                );
                self.mark_changed();
            }
            UICommand::EditTitle => {
                self.overlay = None;
                self.pan.clear();
                self.editing_title = Some(self.docs[self.current].level.name.clone());
            }
            UICommand::OpenLevels => {
                self.open_overlay(Overlay::Jump);
            }
            UICommand::CloseOverlay => self.overlay = None,
            UICommand::Home => {
                self.camera_x = 0.0;
                self.camera_y = 0.0;
            }
            UICommand::Save => {
                save(&mut self.docs[self.current]);
                self.retitle = true;
            }
            UICommand::Play => {
                launch_game(&self.docs[self.current]);
                // Reset held keys so any held during the game don't carry over.
                self.pan.clear();
            }
            UICommand::Quit => {
                if self.has_unsaved() && !self.quit_confirm {
                    self.quit_confirm = true;
                    self.retitle = true;
                    println!(
                        "Unsaved changes! Press Esc/Q again to quit without saving, or Ctrl+S to save."
                    );
                } else {
                    self.quit = true;
                }
            }
        }
    }

    /// Switch the active mode, clearing the per-mode transient state both the
    /// key and button paths reset.
    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.dragging = None;
        self.start_new = false;
        // The door selection only makes sense in Exit mode; drop it otherwise.
        if mode != Mode::Exit {
            self.selected_door = None;
        }
        // The tile selection only makes sense in Select mode; drop it otherwise.
        if mode != Mode::Select {
            self.selection = None;
        }
        self.select_drag = None;
        self.retitle = true;
        println!("Mode: {}", mode.name());
    }

    /// The level id a newly painted exit door is routed to by default: the next
    /// level in the list (matching the old linear progression), or this level
    /// when it is the only one.
    pub fn default_exit_dest(&self) -> String {
        let n = self.docs.len();
        let next = (self.current + 1) % n;
        self.docs[next].level.id.clone()
    }

    /// Handle a mouse-button press anywhere in the editor window.
    pub fn pointer_down(&mut self, mouse_btn: MouseButton, x: i32, y: i32) {
        self.clear_quit_confirm();
        if self.editing_title.is_some() {
            if mouse_btn == MouseButton::Left && !in_title_dialog(x, y) {
                self.cancel_title();
            }
        } else if self.overlay.is_some() {
            // While the level overlay is up it captures every click.
            self.overlay_click(mouse_btn, x, y);
        } else if y < TOP_BAR_HEIGHT {
            if let Some(cmd) = topbar_command(mouse_btn, x, y) {
                self.execute(cmd);
            }
        } else if y >= HUD_TOP {
            self.hud_click(mouse_btn, x, y);
        } else {
            self.play_area_click(mouse_btn, x, y);
        }
    }

    /// Handle pointer motion while a mouse button may be held.
    pub fn pointer_drag(&mut self, x: i32, y: i32, left: bool, right: bool) {
        self.mouse = (x, y);
        if self.editing_title.is_some() || self.overlay.is_some() {
            return;
        }
        match self.mode {
            Mode::Path => {
                if left
                    && path_edit::drag_path(
                        &mut self.docs[self.current].level,
                        self.active_block,
                        self.dragging,
                        x,
                        y,
                        self.camera_x,
                        self.camera_y,
                    )
                {
                    self.mark_changed();
                }
            }
            Mode::Deco => {
                if in_deco_picker(x, y) {
                    return;
                }
                let changed = if left {
                    place_deco(
                        &mut self.docs[self.current].level,
                        self.deco_sprite,
                        self.deco_layer,
                        x,
                        y,
                        self.camera_x,
                        self.camera_y,
                    )
                } else if right {
                    erase_deco(
                        &mut self.docs[self.current].level,
                        self.deco_layer,
                        x,
                        y,
                        self.camera_x,
                        self.camera_y,
                    )
                } else {
                    false
                };
                if changed {
                    self.mark_changed();
                }
            }
            Mode::Normal if (TILE_AREA_TOP..HUD_TOP).contains(&y) => {
                let tool = if left {
                    Some(self.palette[self.selected])
                } else if right {
                    Some(Tool::Erase)
                } else {
                    None
                };
                if let Some(tool) = tool {
                    let dest = self.default_exit_dest();
                    if apply_tool(
                        &mut self.docs[self.current].level,
                        tool,
                        &dest,
                        x,
                        y,
                        self.camera_x,
                        self.camera_y,
                    ) {
                        self.mark_changed();
                    }
                }
            }
            Mode::Exit if (TILE_AREA_TOP..HUD_TOP).contains(&y) => {
                // Drag to paint coins/doors or erase with right button, without
                // accidentally overwriting an existing door when left-dragging
                // a non-door tool.
                if left {
                    let tool = self.exit_palette[self.exit_tool];
                    self.apply_exit_left(tool, x, y, false);
                } else if right {
                    let dest = self.default_exit_dest();
                    if apply_tool(
                        &mut self.docs[self.current].level,
                        Tool::Erase,
                        &dest,
                        x,
                        y,
                        self.camera_x,
                        self.camera_y,
                    ) {
                        self.mark_changed();
                    }
                }
            }
            Mode::Select => {
                // Rubber-band: grow the selection to the cursor. A move drag
                // needs no state here — its preview follows the mouse.
                if let Some(SelectDrag::Marquee { anchor }) = self.select_drag
                    && let Some(tile) = cursor_tile(
                        &self.docs[self.current].level,
                        x,
                        y,
                        self.camera_x,
                        self.camera_y,
                    )
                {
                    self.selection = Some(Selection::from_corners(anchor, tile));
                }
            }
            _ => {}
        }
    }

    /// Handle a click in the bottom HUD bar.
    fn hud_click(&mut self, mouse_btn: MouseButton, x: i32, y: i32) {
        match self.mode {
            Mode::Normal => {
                if mouse_btn == MouseButton::Left
                    && let Some(slot) = palette_slot_at(x, self.palette.len())
                {
                    self.selected = slot;
                    self.retitle = true;
                }
            }
            Mode::Path => {
                if let Some(cmd) = path_menu_command(mouse_btn, x, y) {
                    self.execute(cmd);
                }
            }
            Mode::Exit => {
                if mouse_btn == MouseButton::Left {
                    if let Some(slot) = palette_slot_at(x, self.exit_palette.len()) {
                        self.exit_tool = slot;
                        self.retitle = true;
                    } else if self.selected_door.is_some()
                        && exit_dest_btn(self.exit_palette.len()).contains(x, y)
                    {
                        self.open_overlay(Overlay::PickDest);
                    }
                }
            }
            Mode::Deco | Mode::Select => {}
        }
    }

    /// Handle a mouse click inside the play area (between top bar and HUD).
    fn play_area_click(&mut self, mouse_btn: MouseButton, x: i32, y: i32) {
        match self.mode {
            Mode::Exit => match mouse_btn {
                MouseButton::Left => {
                    let tool = self.exit_palette[self.exit_tool];
                    self.apply_exit_left(tool, x, y, true);
                }
                MouseButton::Right => {
                    let dest = self.default_exit_dest();
                    if apply_tool(
                        &mut self.docs[self.current].level,
                        Tool::Erase,
                        &dest,
                        x,
                        y,
                        self.camera_x,
                        self.camera_y,
                    ) {
                        self.mark_changed();
                    }
                    let tile = cursor_tile(
                        &self.docs[self.current].level,
                        x,
                        y,
                        self.camera_x,
                        self.camera_y,
                    );
                    if self.selected_door == tile {
                        self.selected_door = None;
                    }
                }
                _ => {}
            },
            Mode::Deco => {
                if in_deco_picker(x, y) {
                    if mouse_btn == MouseButton::Left
                        && let Some(s) = picker_sprite_at(x, y)
                    {
                        self.deco_sprite = s;
                        self.retitle = true;
                    }
                } else {
                    let changed = match mouse_btn {
                        MouseButton::Left => place_deco(
                            &mut self.docs[self.current].level,
                            self.deco_sprite,
                            self.deco_layer,
                            x,
                            y,
                            self.camera_x,
                            self.camera_y,
                        ),
                        MouseButton::Right => erase_deco(
                            &mut self.docs[self.current].level,
                            self.deco_layer,
                            x,
                            y,
                            self.camera_x,
                            self.camera_y,
                        ),
                        _ => false,
                    };
                    if changed {
                        self.mark_changed();
                    }
                }
            }
            Mode::Path => {
                let changed = match mouse_btn {
                    MouseButton::Left => path_edit::path_left_click(
                        &mut self.docs[self.current].level,
                        &mut self.active_block,
                        &mut self.dragging,
                        &mut self.start_new,
                        x,
                        y,
                        self.camera_x,
                        self.camera_y,
                    ),
                    MouseButton::Right => path_edit::path_right_click(
                        &mut self.docs[self.current].level,
                        &mut self.active_block,
                        x,
                        y,
                        self.camera_x,
                        self.camera_y,
                    ),
                    _ => false,
                };
                if changed {
                    self.mark_changed();
                }
            }
            Mode::Select => self.select_press(mouse_btn, x, y),
            Mode::Normal => {
                let tool = match mouse_btn {
                    MouseButton::Left => self.palette[self.selected],
                    MouseButton::Right => Tool::Erase,
                    _ => return,
                };
                let dest = self.default_exit_dest();
                if apply_tool(
                    &mut self.docs[self.current].level,
                    tool,
                    &dest,
                    x,
                    y,
                    self.camera_x,
                    self.camera_y,
                ) {
                    self.mark_changed();
                }
            }
        }
    }

    /// Apply a left-click (or left-drag) in Exit mode. Clicking an existing
    /// door selects it instead of overwriting it with coins/erase; only the
    /// opposite door tool converts it (normal <-> secret). Right-click still
    /// erases doors.
    fn apply_exit_left(&mut self, tool: Tool, x: i32, y: i32, update_selection: bool) {
        let Some(tile) = cursor_tile(
            &self.docs[self.current].level,
            x,
            y,
            self.camera_x,
            self.camera_y,
        ) else {
            return;
        };

        let existing_is_door = is_door(&self.docs[self.current].level, tile);
        let tool_is_door = matches!(tool, Tool::Tile(tiles::EXIT | tiles::SECRET_EXIT));

        // On an existing door, only allow converting between normal and secret
        // doors; otherwise leave the door intact so clicking it just selects it.
        if !existing_is_door || tool_is_door {
            let dest = self.default_exit_dest();
            if apply_tool(
                &mut self.docs[self.current].level,
                tool,
                &dest,
                x,
                y,
                self.camera_x,
                self.camera_y,
            ) {
                self.mark_changed();
            }
        }

        if update_selection {
            self.selected_door =
                is_door(&self.docs[self.current].level, tile).then_some(tile);
        }
    }

    /// Handle a click while the level overlay is open: a row either jumps to that
    /// level or assigns it as the selected door's destination; a click off the
    /// rows dismisses the overlay.
    pub fn overlay_click(&mut self, btn: MouseButton, x: i32, y: i32) {
        if btn != MouseButton::Left {
            return;
        }
        let Some(overlay) = self.overlay else {
            return;
        };
        let count = self.overlay_row_count(overlay);
        match overlay_row_at(count, self.overlay_scroll, x, y) {
            Some(i) => {
                // In browse mode, clicking a row's up/down reorder button moves
                // that level group without closing the overlay.
                if overlay == Overlay::Jump
                    && let Some((up_btn, down_btn)) =
                        overlay_move_buttons(count, self.overlay_scroll, i)
                {
                    let groups = level_groups(&self.docs);
                    if let Some(g_idx) = groups.iter().position(|g| g.start == i) {
                        if up_btn.contains(x, y) {
                            self.move_level_group(g_idx, -1);
                            return;
                        }
                        if down_btn.contains(x, y) {
                            self.move_level_group(g_idx, 1);
                            return;
                        }
                    }
                }
                match overlay {
                    Overlay::Jump => self.switch_to = Some(i),
                    Overlay::PickDest => {
                        let dest = if i == self.docs.len() {
                            rustgame::level::END_DEST.to_string()
                        } else {
                            self.docs[i].level.id.clone()
                        };
                        if let Some(tile) = self.selected_door
                            && let Some(door) = self.docs[self.current]
                                .level
                                .exits
                                .iter_mut()
                                .find(|e| e.tile == tile)
                        {
                            door.dest = dest;
                            self.mark_changed();
                        }
                    }
                }
                self.overlay = None;
            }
            // A click anywhere outside the list rows closes the overlay.
            None if !in_overlay(count, x, y) => self.overlay = None,
            None => {}
        }
    }

    /// Handle a mouse-button press in the tile area while in [`Mode::Select`].
    /// Left inside the current selection starts a move (a copy while Ctrl is
    /// held); left elsewhere starts a fresh rubber-band selection; right clears
    /// the selection.
    pub fn select_press(&mut self, btn: MouseButton, x: i32, y: i32) {
        let Some(tile) = cursor_tile(
            &self.docs[self.current].level,
            x,
            y,
            self.camera_x,
            self.camera_y,
        ) else {
            return;
        };
        match btn {
            MouseButton::Left => {
                if let Some(sel) = self.selection.filter(|s| s.contains(tile)) {
                    let grab = (tile.0 - sel.min.0, tile.1 - sel.min.1);
                    self.select_drag = Some(SelectDrag::Move {
                        grab,
                        copy: self.pan.ctrl(),
                    });
                } else {
                    self.selection = Some(Selection::from_corners(tile, tile));
                    self.select_drag = Some(SelectDrag::Marquee { anchor: tile });
                }
            }
            MouseButton::Right => {
                self.selection = None;
                self.select_drag = None;
            }
            _ => {}
        }
    }

    /// End a Select-mode pointer drag: commit a pending move/copy of the block to
    /// wherever the cursor released, then clear the drag. A no-op for a rubber-band
    /// drag (the selection was already updated as the cursor moved).
    pub fn finish_select_drag(&mut self) {
        let Some(SelectDrag::Move { grab, copy }) = self.select_drag.take() else {
            return;
        };
        let Some(sel) = self.selection else {
            return;
        };
        let camera_x = self.camera_x as i32;
        let render_cam_y = self.camera_y as i32 - TILE_AREA_TOP;
        let Some(cursor) = cursor_tile_i(self.mouse, camera_x, render_cam_y) else {
            return;
        };
        let (w, h) = {
            let level = &self.docs[self.current].level;
            (level.width(), level.height())
        };
        let target = clamp_move_target(w, h, sel, grab, cursor);
        if target == sel.min {
            return;
        }
        let dest = self.default_exit_dest();
        move_selection(&mut self.docs[self.current].level, sel, target, copy, &dest);
        self.selection = Some(Selection::at(target, sel.width(), sel.height()));
        self.mark_changed();
    }

    /// Queue a move by `delta` levels (negative = previous), wrapping around.
    fn switch_level(&mut self, delta: isize) {
        let n = self.docs.len();
        let next = (self.current as isize + delta).rem_euclid(n as isize) as usize;
        self.switch_to = Some(next);
    }

    /// Mark the current level edited: flag it for redraw and a title refresh.
    pub fn mark_changed(&mut self) {
        self.docs[self.current].modified = true;
        self.dirty = true;
        self.retitle = true;
    }

    /// Apply a pending level switch, resetting the per-level view state.
    pub fn apply_switch(&mut self) {
        if let Some(index) = self.switch_to.take() {
            self.current = index;
            self.camera_x = 0.0;
            self.camera_y = 0.0;
            self.pan.clear();
            self.active_block = None;
            self.dragging = None;
            self.start_new = false;
            self.selected_door = None;
            self.selection = None;
            self.select_drag = None;
            self.dirty = true;
            self.retitle = true;
        }
    }

    /// Rebuild the rendered view from the level data after an edit.
    pub fn rebuild_if_dirty(&mut self) {
        if self.dirty {
            self.tilemap = TileMap::from_level(&self.docs[self.current].level);
            self.player = spawn_player(&self.docs[self.current].level);
            self.dirty = false;
        }
    }

    /// Advance the camera by the held pan keys and clamp it to the level.
    pub fn update_camera(&mut self, delta_time: f32) {
        let pan = PAN_SPEED * delta_time;
        if self.pan.left() {
            self.camera_x -= pan;
        }
        if self.pan.right() {
            self.camera_x += pan;
        }
        if self.pan.up() {
            self.camera_y -= pan;
        }
        if self.pan.down() {
            self.camera_y += pan;
        }

        let tile_area_h = (HUD_TOP - TILE_AREA_TOP) as f32;
        let level_width = self.tilemap.width as f32 * TILE_SIZE;
        let level_height = self.tilemap.height as f32 * TILE_SIZE;
        let max_camera_x = (level_width - VIEW_WIDTH as f32).max(0.0);
        let max_camera_y = (level_height - tile_area_h).max(0.0);
        self.camera_x = self.camera_x.clamp(0.0, max_camera_x);
        self.camera_y = self.camera_y.clamp(0.0, max_camera_y);
    }

    /// Refresh the SDL window title with the current level, dimensions, and
    /// active mode/tool (plus any unsaved-quit prompt).
    pub fn update_title(&self, canvas: &mut WindowCanvas) {
        let doc = &self.docs[self.current];
        let name = if doc.level.name.is_empty() {
            "(unnamed)"
        } else {
            doc.level.name.as_str()
        };
        let modified = if doc.modified { "*" } else { "" };
        let context = match self.mode {
            Mode::Normal => format!("Tool: {}", self.palette[self.selected].name()),
            Mode::Exit => format!("Exit: {}", self.exit_palette[self.exit_tool].name()),
            Mode::Deco => format!(
                "Deco: {} #{}",
                layer_name(self.deco_layer),
                self.deco_sprite
            ),
            Mode::Path => "Mode: Path".to_string(),
            Mode::Select => "Mode: Select".to_string(),
        };
        let prompt = if self.quit_confirm {
            "   |   Unsaved changes! Press Esc/Q again to quit"
        } else {
            ""
        };
        let title = format!(
            "Level Editor  [Lv {}]  {}{}   |   {}x{}   |   {}{}",
            level_code(&doc.level.id, self.current),
            name,
            modified,
            doc.level.width(),
            doc.level.height(),
            context,
            prompt,
        );
        let _ = canvas.window_mut().set_title(&title);
    }
}

/// Short display number for a level, derived from its `id` when it starts with
/// `"level"` followed by digits (e.g. `"level04"` -> `"4"`, `"level04b"` ->
/// `"4b"`, `"level11"` -> `"11"`), falling back to its 1-based index otherwise.
pub fn level_code(id: &str, fallback_index: usize) -> String {
    if let Some(rest) = id.strip_prefix("level") {
        let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits_len > 0 {
            let (digits, suffix) = rest.split_at(digits_len);
            let trimmed = digits.trim_start_matches('0');
            let num = if trimmed.is_empty() { "0" } else { trimmed };
            return format!("{num}{suffix}");
        }
    }
    (fallback_index + 1).to_string()
}

/// Map a key press (with its modifiers) to the [`UICommand`] it triggers, if
/// any. Returns `None` for keys handled directly in the loop (panning) or that
/// are unbound, so the caller can fall through to those.
pub fn key_command(key: Keycode, ctrl: bool, shift: bool, mode: Mode) -> Option<UICommand> {
    // Ctrl+Arrow resizes the canvas (Ctrl+Shift+Arrow shrinks instead of grows).
    let resize_edge = match key {
        Keycode::Up if ctrl => Some(Edge::Top),
        Keycode::Down if ctrl => Some(Edge::Bottom),
        Keycode::Left if ctrl => Some(Edge::Left),
        Keycode::Right if ctrl => Some(Edge::Right),
        _ => None,
    };
    if let Some(edge) = resize_edge {
        return Some(UICommand::Resize {
            edge,
            shrink: shift,
        });
    }

    Some(match key {
        Keycode::S if ctrl => UICommand::Save,
        Keycode::Escape | Keycode::Q => UICommand::Quit,
        Keycode::Comma | Keycode::PageUp => UICommand::PrevLevel,
        Keycode::Period | Keycode::PageDown => UICommand::NextLevel,
        Keycode::Home => UICommand::Home,
        Keycode::G => UICommand::ToggleGrid,
        Keycode::C if !ctrl => UICommand::ToggleCameraLockBottom,
        Keycode::T if !ctrl => UICommand::EditTitle,
        Keycode::F1 => UICommand::SetMode(Mode::Normal),
        Keycode::F2 => UICommand::SetMode(Mode::Path),
        Keycode::F3 => UICommand::CycleDecoMode,
        Keycode::F4 => UICommand::SetMode(Mode::Exit),
        Keycode::F5 => UICommand::SetMode(Mode::Select),
        Keycode::N if mode == Mode::Path => UICommand::NewBlock,
        Keycode::Tab if mode == Mode::Path => UICommand::CycleBlock,
        Keycode::L if mode == Mode::Path => UICommand::ToggleLoop,
        Keycode::X if mode == Mode::Path => UICommand::ToggleDeadly,
        Keycode::Delete | Keycode::Backspace if mode == Mode::Path => UICommand::DeleteBlock,
        Keycode::Delete | Keycode::Backspace if mode == Mode::Select => UICommand::EraseSelection,
        // Tab opens the level browser everywhere except path mode (where it
        // cycles blocks).
        Keycode::Tab => UICommand::OpenLevels,
        _ => return None,
    })
}

/// Map a mouse-button press in the top toolbar to the [`UICommand`] it
/// triggers, if it hit a button. Left-click on a resize button grows, right
/// shrinks; the other toolbar buttons only respond to the left button.
pub fn topbar_command(btn: MouseButton, x: i32, y: i32) -> Option<UICommand> {
    if btn == MouseButton::Left {
        if LEVELS_BTN.contains(x, y) {
            return Some(UICommand::OpenLevels);
        } else if NORMAL_BTN.contains(x, y) {
            return Some(UICommand::SetMode(Mode::Normal));
        } else if BLOCK_BTN.contains(x, y) {
            return Some(UICommand::SetMode(Mode::Path));
        } else if DECO_BTN.contains(x, y) {
            return Some(UICommand::CycleDecoMode);
        } else if EXIT_BTN.contains(x, y) {
            return Some(UICommand::SetMode(Mode::Exit));
        } else if SELECT_BTN.contains(x, y) {
            return Some(UICommand::SetMode(Mode::Select));
        } else if CAM_LOCK_BTN.contains(x, y) {
            return Some(UICommand::ToggleCameraLockBottom);
        } else if TITLE_BTN.contains(x, y) {
            return Some(UICommand::EditTitle);
        } else if PLAY_BTN.contains(x, y) {
            return Some(UICommand::Play);
        }
    }
    if btn != MouseButton::Left && btn != MouseButton::Right {
        return None;
    }
    // Resize buttons respond only to left (grow) or right (shrink).
    let edge = if RESIZE_TOP_BTN.contains(x, y) {
        Some(Edge::Top)
    } else if RESIZE_BOT_BTN.contains(x, y) {
        Some(Edge::Bottom)
    } else if RESIZE_LEFT_BTN.contains(x, y) {
        Some(Edge::Left)
    } else if RESIZE_RIGHT_BTN.contains(x, y) {
        Some(Edge::Right)
    } else {
        None
    };
    edge.map(|edge| UICommand::Resize {
        edge,
        shrink: btn == MouseButton::Right,
    })
}

/// Map a left-click in the path-mode HUD menu to the [`UICommand`] it triggers.
pub fn path_menu_command(btn: MouseButton, x: i32, y: i32) -> Option<UICommand> {
    if btn != MouseButton::Left {
        return None;
    }
    if PATH_NEW_BTN.contains(x, y) {
        Some(UICommand::NewBlock)
    } else if PATH_LOOP_BTN.contains(x, y) {
        Some(UICommand::ToggleLoop)
    } else if PATH_DEADLY_BTN.contains(x, y) {
        Some(UICommand::ToggleDeadly)
    } else if PATH_DEL_BTN.contains(x, y) {
        Some(UICommand::DeleteBlock)
    } else {
        None
    }
}

pub fn spawn_player(level: &LevelData) -> Player {
    Player::new(level.spawn.0, level.spawn.1)
}

/// Test-play the level currently being edited: write it to a clean per-process
/// temp directory on its own and launch the game there. The temp dir contains
/// only one level, and its exit doors may point at levels that aren't in it;
/// the game tolerates an unresolvable door target by simply restarting the
/// level. Blocks until the game window closes.
fn launch_game(doc: &Document) {
    let tmp = std::env::temp_dir().join(format!("rustgame_preview_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    if let Err(e) = std::fs::create_dir_all(&tmp) {
        eprintln!("Failed to create temp dir: {e}");
        return;
    }
    if let Err(e) = std::fs::write(tmp.join("level.txt"), doc.level.to_text()) {
        eprintln!("Failed to write preview level: {e}");
        return;
    }

    let bin_name = format!("rustgame{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(&bin_name)));

    let status = exe
        .filter(|p| p.exists())
        .map(|p| {
            std::process::Command::new(p)
                .args(["--levels-dir", tmp.to_str().unwrap_or("levels")])
                .status()
        })
        .unwrap_or_else(|| {
            std::process::Command::new("cargo")
                .args(["run", "--bin", "rustgame", "--", "--levels-dir"])
                .arg(tmp.to_str().unwrap_or("levels"))
                .status()
        });

    if let Err(e) = status {
        eprintln!("Failed to launch game: {e}");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

fn save(doc: &mut Document) {
    match std::fs::write(&doc.path, doc.level.to_text()) {
        Ok(()) => {
            doc.modified = false;
            println!("Saved {}", doc.path.display());
        }
        Err(e) => eprintln!("Failed to save {}: {}", doc.path.display(), e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{click_at, empty_level};

    fn test_editor() -> Editor {
        let mut level = empty_level();
        level.id = "level01".to_string();
        let docs = vec![Document {
            path: PathBuf::from("level01.txt"),
            level,
            modified: false,
        }];
        let palette = vec![Tool::Erase, Tool::Spawn, Tool::Tile(tiles::SOLID)];
        let exit_palette = vec![
            Tool::Erase,
            Tool::Tile(tiles::EXIT),
            Tool::Tile(tiles::SECRET_EXIT),
            Tool::Tile(tiles::COIN),
            Tool::Tile(tiles::RED_COIN),
        ];
        Editor::new(docs, palette, exit_palette)
    }

    #[test]
    fn quit_requires_confirmation_when_unsaved() {
        let mut ed = test_editor();
        ed.mark_changed();

        ed.execute(UICommand::Quit);
        assert!(!ed.quit, "first quit should prompt instead of exiting");
        assert!(ed.quit_confirm);

        // Any other command dismisses the prompt.
        ed.execute(UICommand::ToggleGrid);
        assert!(!ed.quit_confirm);

        // Two consecutive quits confirm and exit.
        ed.execute(UICommand::Quit);
        assert!(ed.quit_confirm && !ed.quit);
        ed.execute(UICommand::Quit);
        assert!(ed.quit);
    }

    #[test]
    fn f3_and_deco_button_share_cycle_deco_behavior() {
        let mut ed = test_editor();
        // Start from Foreground so we verify entering Deco mode resets to Background.
        ed.deco_layer = DecoLayer::Foreground;
        assert_eq!(
            key_command(Keycode::F3, false, false, Mode::Normal),
            Some(UICommand::CycleDecoMode)
        );

        ed.execute(UICommand::CycleDecoMode);
        assert!(ed.mode == Mode::Deco && ed.deco_layer == DecoLayer::Background);

        ed.execute(UICommand::CycleDecoMode);
        assert!(ed.mode == Mode::Deco && ed.deco_layer == DecoLayer::Foreground);
    }

    #[test]
    fn exit_mode_click_selects_existing_door_without_overwriting() {
        let mut ed = test_editor();
        ed.execute(UICommand::SetMode(Mode::Exit));

        // Paint a normal exit door at (3, 3) with exit_tool = 1 (Tool::Tile(EXIT)).
        let (x, y) = click_at(3, 3);
        ed.pointer_down(MouseButton::Left, x, y);
        assert_eq!(ed.docs[0].level.tiles[3][3], tiles::EXIT);
        assert_eq!(ed.selected_door, Some((3, 3)));

        // Switch to Coin tool and click the door: should select, not overwrite.
        ed.selected_door = None;
        ed.exit_tool = 3; // Tool::Tile(COIN)
        ed.pointer_down(MouseButton::Left, x, y);
        assert_eq!(ed.docs[0].level.tiles[3][3], tiles::EXIT);
        assert_eq!(ed.selected_door, Some((3, 3)));

        // Right-click still erases the door.
        ed.pointer_down(MouseButton::Right, x, y);
        assert_eq!(ed.docs[0].level.tiles[3][3], tiles::EMPTY);
        assert_eq!(ed.selected_door, None);
    }

    #[test]
    fn topbar_resize_ignores_middle_click() {
        let (cx, cy) = RESIZE_TOP_BTN.center();
        assert_eq!(
            topbar_command(MouseButton::Middle, cx, cy),
            None,
            "middle click must not trigger resize"
        );
        assert_eq!(
            topbar_command(MouseButton::Left, cx, cy),
            Some(UICommand::Resize {
                edge: Edge::Top,
                shrink: false
            })
        );
        assert_eq!(
            topbar_command(MouseButton::Right, cx, cy),
            Some(UICommand::Resize {
                edge: Edge::Top,
                shrink: true
            })
        );
    }

    #[test]
    fn resize_clears_stale_selection_and_selected_door() {
        let mut ed = test_editor();
        ed.selection = Some(Selection::from_corners((8, 8), (9, 9)));
        ed.selected_door = Some((9, 9));
        ed.execute(UICommand::Resize {
            edge: Edge::Right,
            shrink: true,
        });
        assert_eq!(ed.selection, None);
        assert_eq!(ed.selected_door, None);
    }

    #[test]
    fn camera_lock_toggle_updates_level_and_marks_modified() {
        let mut ed = test_editor();
        assert!(!ed.docs[0].level.camera_lock_bottom);
        assert!(!ed.docs[0].modified);

        let (cx, cy) = CAM_LOCK_BTN.center();
        assert_eq!(
            topbar_command(MouseButton::Left, cx, cy),
            Some(UICommand::ToggleCameraLockBottom)
        );
        assert_eq!(
            key_command(Keycode::C, false, false, Mode::Normal),
            Some(UICommand::ToggleCameraLockBottom)
        );

        ed.execute(UICommand::ToggleCameraLockBottom);
        assert!(ed.docs[0].level.camera_lock_bottom);
        assert!(ed.docs[0].modified);

        ed.execute(UICommand::ToggleCameraLockBottom);
        assert!(!ed.docs[0].level.camera_lock_bottom);
    }

    #[test]
    fn level_code_formats_main_and_branch_ids() {
        assert_eq!(level_code("level01", 0), "1");
        assert_eq!(level_code("level04", 3), "4");
        assert_eq!(level_code("level04b", 4), "4b");
        assert_eq!(level_code("level06b", 7), "6b");
        assert_eq!(level_code("level11", 12), "11");
        assert_eq!(level_code("level00", 0), "0");
        assert_eq!(level_code("custom", 5), "6");
        assert_eq!(level_code("", 2), "3");
    }

    #[test]
    fn title_edit_updates_name_and_marks_modified_only_on_change() {
        let mut ed = test_editor();
        ed.docs[0].level.name = "Old Name".to_string();

        let (cx, cy) = TITLE_BTN.center();
        assert_eq!(
            topbar_command(MouseButton::Left, cx, cy),
            Some(UICommand::EditTitle)
        );
        assert_eq!(
            key_command(Keycode::T, false, false, Mode::Normal),
            Some(UICommand::EditTitle)
        );

        // Cancel leaves the name untouched and clean.
        ed.execute(UICommand::EditTitle);
        assert_eq!(ed.editing_title.as_deref(), Some("Old Name"));
        ed.title_push_str("!!!");
        ed.cancel_title();
        assert_eq!(ed.editing_title, None);
        assert_eq!(ed.docs[0].level.name, "Old Name");
        assert!(!ed.docs[0].modified);

        // Confirming unchanged text does not mark modified.
        ed.execute(UICommand::EditTitle);
        ed.confirm_title();
        assert!(!ed.docs[0].modified);

        // Editing, filtering non-ASCII/control chars, backspacing, and confirming.
        ed.execute(UICommand::EditTitle);
        ed.title_clear();
        ed.title_push_str("  New\n Title\t!  ");
        ed.title_backspace();
        ed.title_backspace();
        ed.title_backspace();
        ed.title_push_str("? ");
        ed.confirm_title();
        assert_eq!(ed.editing_title, None);
        assert_eq!(ed.docs[0].level.name, "New Title?");
        assert!(ed.docs[0].modified);
        assert!(ed.retitle);
    }

    #[test]
    fn path_menu_buttons_map_to_commands() {
        let cases = [
            (PATH_NEW_BTN, UICommand::NewBlock),
            (PATH_LOOP_BTN, UICommand::ToggleLoop),
            (PATH_DEADLY_BTN, UICommand::ToggleDeadly),
            (PATH_DEL_BTN, UICommand::DeleteBlock),
        ];
        for (btn, expected) in cases {
            let (cx, cy) = btn.center();
            assert_eq!(path_menu_command(MouseButton::Left, cx, cy), Some(expected));
            assert_eq!(path_menu_command(MouseButton::Right, cx, cy), None);
        }
    }
}
