use sdl2::EventPump;
use sdl2::GameControllerSubsystem;
use sdl2::controller::{Axis, Button, GameController};
use sdl2::event::Event;
use sdl2::keyboard::Keycode;
use std::collections::{HashMap, HashSet};

/// The inputs the game consumes each frame. Quitting is not part of this
/// state — it is queried separately via [`InputSource::should_quit`].
#[derive(Debug, Default, Clone)]
pub struct InputState {
    pub left: bool,
    pub right: bool,
    pub down: bool,
    pub jump: bool,
    pub jump_pressed: bool,
    /// Held run modifier: horizontal speed builds toward a higher top speed
    /// instead of being pinned at walking pace. See [`crate::player`].
    pub run: bool,
}

impl InputState {
    pub fn new() -> Self {
        Self::default()
    }
}

/// Trait for abstracting input sources
pub trait InputSource {
    /// Update and return the current input state
    fn poll(&mut self) -> InputState;
    /// Check if the application should quit
    fn should_quit(&self) -> bool;
}

/// Analog sticks rest near zero but rarely exactly zero, so directions only
/// register past this magnitude (axis values span the full i16 range).
const AXIS_DEADZONE: i16 = 8000;

/// SDL-based input for production use. Handles both keyboard and game
/// controllers; the two are merged so either can drive the game and any
/// connected controller works. Individual keys, buttons and per-controller
/// stick positions are tracked so releasing one binding (e.g. `A` while
/// `Left` is held) or unplugging a controller never leaves inputs stuck or
/// prematurely cleared.
pub struct SdlInput {
    event_pump: EventPump,
    controller_subsystem: GameControllerSubsystem,
    /// Open controllers, keyed by instance id. Kept alive so SDL keeps
    /// delivering their events; controllers are opened/closed as they are
    /// plugged in and out.
    controllers: HashMap<u32, GameController>,
    pressed_keys: HashSet<Keycode>,
    /// Held buttons per controller instance id.
    pressed_buttons: HashMap<u32, HashSet<Button>>,
    /// Latest left-stick X value per controller instance id.
    stick_x: HashMap<u32, i16>,
    /// Latest left-stick Y value per controller instance id.
    stick_y: HashMap<u32, i16>,
    prev_jump: bool,
    prev_confirm: bool,
    confirm_pressed: bool,
    quit: bool,
}

impl SdlInput {
    pub fn new(event_pump: EventPump, controller_subsystem: GameControllerSubsystem) -> Self {
        Self {
            event_pump,
            controller_subsystem,
            controllers: HashMap::new(),
            pressed_keys: HashSet::new(),
            pressed_buttons: HashMap::new(),
            stick_x: HashMap::new(),
            stick_y: HashMap::new(),
            prev_jump: false,
            prev_confirm: false,
            confirm_pressed: false,
            quit: false,
        }
    }

    /// True on the frame Space, Enter, or gamepad A transitions from released
    /// to pressed (used for UI prompts like the end-of-game summary screen).
    pub fn confirm_pressed(&self) -> bool {
        self.confirm_pressed
    }
}

impl InputSource for SdlInput {
    fn poll(&mut self) -> InputState {
        for event in self.event_pump.poll_iter() {
            match event {
                Event::Quit { .. }
                | Event::KeyDown {
                    keycode: Some(Keycode::Escape),
                    ..
                } => self.quit = true,
                Event::KeyDown {
                    keycode: Some(key), ..
                } => {
                    self.pressed_keys.insert(key);
                }
                Event::KeyUp {
                    keycode: Some(key), ..
                } => {
                    self.pressed_keys.remove(&key);
                }
                Event::ControllerDeviceAdded { which, .. } => {
                    if let Ok(controller) = self.controller_subsystem.open(which) {
                        self.controllers
                            .insert(controller.instance_id(), controller);
                    }
                }
                Event::ControllerDeviceRemoved { which, .. } => {
                    self.controllers.remove(&which);
                    self.pressed_buttons.remove(&which);
                    self.stick_x.remove(&which);
                    self.stick_y.remove(&which);
                }
                Event::ControllerButtonDown { which, button, .. } => {
                    if button == Button::Start {
                        self.quit = true;
                    }
                    self.pressed_buttons.entry(which).or_default().insert(button);
                }
                Event::ControllerButtonUp { which, button, .. } => {
                    if let Some(buttons) = self.pressed_buttons.get_mut(&which) {
                        buttons.remove(&button);
                    }
                }
                Event::ControllerAxisMotion {
                    which,
                    axis: Axis::LeftX,
                    value,
                    ..
                } => {
                    self.stick_x.insert(which, value);
                }
                Event::ControllerAxisMotion {
                    which,
                    axis: Axis::LeftY,
                    value,
                    ..
                } => {
                    self.stick_y.insert(which, value);
                }
                _ => {}
            }
        }

        let key_left = self.pressed_keys.contains(&Keycode::Left)
            || self.pressed_keys.contains(&Keycode::A);
        let key_right = self.pressed_keys.contains(&Keycode::Right)
            || self.pressed_keys.contains(&Keycode::D);
        let key_down = self.pressed_keys.contains(&Keycode::Down)
            || self.pressed_keys.contains(&Keycode::S);
        let key_jump = self.pressed_keys.contains(&Keycode::Space);
        let key_run = self.pressed_keys.contains(&Keycode::LShift)
            || self.pressed_keys.contains(&Keycode::RShift);

        let pad_left = self
            .pressed_buttons
            .values()
            .any(|b| b.contains(&Button::DPadLeft))
            || self.stick_x.values().any(|&v| v < -AXIS_DEADZONE);
        let pad_right = self
            .pressed_buttons
            .values()
            .any(|b| b.contains(&Button::DPadRight))
            || self.stick_x.values().any(|&v| v > AXIS_DEADZONE);
        let pad_down = self
            .pressed_buttons
            .values()
            .any(|b| b.contains(&Button::DPadDown))
            || self.stick_y.values().any(|&v| v > AXIS_DEADZONE);
        let pad_jump = self
            .pressed_buttons
            .values()
            .any(|b| b.contains(&Button::A));
        let pad_run = self
            .pressed_buttons
            .values()
            .any(|b| b.contains(&Button::B) || b.contains(&Button::X));

        let jump = key_jump || pad_jump;
        let confirm = jump
            || self.pressed_keys.contains(&Keycode::Return)
            || self.pressed_keys.contains(&Keycode::KpEnter);
        self.confirm_pressed = confirm && !self.prev_confirm;
        self.prev_confirm = confirm;
        let state = InputState {
            left: key_left || pad_left,
            right: key_right || pad_right,
            down: key_down || pad_down,
            jump,
            // Edge-detect a jump press across all sources.
            jump_pressed: jump && !self.prev_jump,
            run: key_run || pad_run,
        };
        self.prev_jump = jump;
        state
    }

    fn should_quit(&self) -> bool {
        self.quit
    }
}

/// Queued input for testing - provides pre-programmed input sequences
pub struct QueuedInput {
    inputs: HashMap<usize, InputState>,
    current_frame: usize,
    default_state: InputState,
}

impl Default for QueuedInput {
    fn default() -> Self {
        Self::new()
    }
}

impl QueuedInput {
    pub fn new() -> Self {
        Self {
            inputs: HashMap::new(),
            current_frame: 0,
            default_state: InputState::new(),
        }
    }

    /// Queue an input state for a specific frame number
    pub fn queue_input(&mut self, frame: usize, state: InputState) {
        self.inputs.insert(frame, state);
    }
}

impl InputSource for QueuedInput {
    fn poll(&mut self) -> InputState {
        let state = self
            .inputs
            .get(&self.current_frame)
            .cloned()
            .unwrap_or_else(|| self.default_state.clone());

        self.current_frame += 1;
        state
    }

    fn should_quit(&self) -> bool {
        false // Tests never quit via input
    }
}
