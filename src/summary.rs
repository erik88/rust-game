//! End-of-game summary overlay rendered once the player clears the final level.

use crate::engine::RunSummary;
use crate::font;
use crate::tiles::{self, TILE_SIZE};
use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};
use sdl2::pixels::Color;
use sdl2::rect::Rect;
use sdl2::render::{BlendMode, Texture, WindowCanvas};

const PANEL_W: i32 = 460;
const PANEL_H: i32 = 360;
const ICON_SIZE: i32 = 40;
const ROW_STEP: i32 = 54;

enum RowIcon {
    Tile(u32),
    Cape,
}

/// Draw the end-of-game summary card over the current frame, showing picked-up
/// and total counts for gold coins, red coins, and capes.
pub fn render(canvas: &mut WindowCanvas, tilemap_texture: &Texture, summary: &RunSummary) {
    canvas.set_blend_mode(BlendMode::Blend);

    // Dim the frozen final level behind the summary card.
    canvas.set_draw_color(Color::RGBA(12, 16, 28, 195));
    let _ = canvas.fill_rect(Rect::new(0, 0, SCREEN_WIDTH, SCREEN_HEIGHT));

    let px = (SCREEN_WIDTH as i32 - PANEL_W) / 2;
    let py = (SCREEN_HEIGHT as i32 - PANEL_H) / 2;
    let panel = Rect::new(px, py, PANEL_W as u32, PANEL_H as u32);

    canvas.set_draw_color(Color::RGBA(24, 28, 42, 245));
    let _ = canvas.fill_rect(panel);
    canvas.set_draw_color(Color::RGB(120, 140, 180));
    let _ = canvas.draw_rect(panel);
    canvas.set_draw_color(Color::RGB(60, 72, 100));
    let _ = canvas.draw_rect(Rect::new(
        px + 2,
        py + 2,
        (PANEL_W - 4) as u32,
        (PANEL_H - 4) as u32,
    ));

    // Title
    let title = "GAME COMPLETE!";
    let title_scale = 3;
    let title_x = px + (PANEL_W - font::text_width(title, title_scale)) / 2;
    let title_y = py + 24;
    font::draw_text(
        canvas,
        title_x,
        title_y,
        title,
        Color::RGB(255, 225, 90),
        title_scale,
    );

    // Top divider
    let div_pad = 36;
    let top_div_y = title_y + font::line_height(title_scale) + 14;
    canvas.set_draw_color(Color::RGB(70, 82, 112));
    let _ = canvas.draw_line((px + div_pad, top_div_y), (px + PANEL_W - div_pad, top_div_y));

    // Collectible rows
    let rows = [
        (
            RowIcon::Tile(tiles::COIN),
            "Gold Coins",
            summary.picked.gold_coins,
            summary.total.gold_coins,
        ),
        (
            RowIcon::Tile(tiles::RED_COIN),
            "Red Coins",
            summary.picked.red_coins,
            summary.total.red_coins,
        ),
        (
            RowIcon::Cape,
            "Capes",
            summary.picked.capes,
            summary.total.capes,
        ),
    ];

    let row_scale = 2;
    let row_text_h = font::line_height(row_scale);
    let icon_x = px + 44;
    let label_x = icon_x + ICON_SIZE + 16;
    let count_right_x = px + PANEL_W - 44;
    let first_row_y = top_div_y + 20;

    for (idx, (icon, label, picked, total)) in rows.into_iter().enumerate() {
        let row_y = first_row_y + idx as i32 * ROW_STEP;
        let icon_dst = Rect::new(icon_x, row_y, ICON_SIZE as u32, ICON_SIZE as u32);

        match icon {
            RowIcon::Tile(tile_id) => {
                let (sx, sy) = tiles::tile_src_xy(tile_id);
                let src = Rect::new(sx, sy, TILE_SIZE as u32, TILE_SIZE as u32);
                let _ = canvas.copy(tilemap_texture, src, icon_dst);
            }
            RowIcon::Cape => {
                tiles::draw_cape(canvas, icon_dst);
            }
        }

        let text_y = row_y + (ICON_SIZE - row_text_h) / 2;
        font::draw_text(
            canvas,
            label_x,
            text_y,
            label,
            Color::RGB(230, 232, 242),
            row_scale,
        );

        let count_text = format!("{} / {}", picked, total);
        let count_x = count_right_x - font::text_width(&count_text, row_scale);
        let count_color = if total > 0 && picked >= total {
            Color::RGB(130, 235, 145)
        } else {
            Color::RGB(245, 245, 250)
        };
        font::draw_text(canvas, count_x, text_y, &count_text, count_color, row_scale);
    }

    // Bottom divider
    let bot_div_y = first_row_y + 3 * ROW_STEP + 6;
    canvas.set_draw_color(Color::RGB(70, 82, 112));
    let _ = canvas.draw_line((px + div_pad, bot_div_y), (px + PANEL_W - div_pad, bot_div_y));

    // Controls prompt
    let replay_msg = "Press Space or Enter to play again";
    let replay_x = px + (PANEL_W - font::text_width(replay_msg, 1)) / 2;
    let replay_y = bot_div_y + 18;
    font::draw_text(
        canvas,
        replay_x,
        replay_y,
        replay_msg,
        Color::RGB(205, 215, 235),
        1,
    );

    let quit_msg = "Press Esc to quit";
    let quit_x = px + (PANEL_W - font::text_width(quit_msg, 1)) / 2;
    let quit_y = replay_y + font::line_height(1) + 6;
    font::draw_text(
        canvas,
        quit_x,
        quit_y,
        quit_msg,
        Color::RGB(155, 165, 185),
        1,
    );
}
