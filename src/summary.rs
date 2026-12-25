//! Gameplay timer HUD and end-of-game summary overlay.

use crate::engine::RunSummary;
use crate::font;
use crate::tiles::{self, TILE_SIZE};
use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};
use sdl2::pixels::Color;
use sdl2::rect::Rect;
use sdl2::render::{BlendMode, Texture, WindowCanvas};

const PANEL_W: i32 = 680;
const PANEL_H: i32 = 480;
const ICON_SIZE: i32 = 40;
const COLLECTIBLE_ROW_STEP: i32 = 56;
const BREAKDOWN_ROW_STEP: i32 = 19;
const MAX_BREAKDOWN_ROWS: usize = 15;

enum RowIcon {
    Tile(u32),
    Cape,
}

/// Format an elapsed duration as a one-decimal second counter (e.g. `"12.4s"`).
pub fn format_seconds(seconds: f32) -> String {
    format!("{:.1}s", seconds.max(0.0))
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(2)).collect();
        out.push_str("..");
        out
    }
}

/// Draw the live per-level timer in the top-right corner during gameplay.
pub fn render_timer_hud(canvas: &mut WindowCanvas, level_seconds: f32) {
    canvas.set_blend_mode(BlendMode::Blend);

    let text = format_seconds(level_seconds);
    let scale = 2;
    let text_w = font::text_width(&text, scale);
    let text_h = font::line_height(scale);

    let pad_x = 10;
    let pad_y = 6;
    let margin = 12;
    let box_w = text_w + pad_x * 2;
    let box_h = text_h + pad_y * 2;
    let box_x = SCREEN_WIDTH as i32 - margin - box_w;
    let box_y = margin;

    let plate = Rect::new(box_x, box_y, box_w as u32, box_h as u32);
    canvas.set_draw_color(Color::RGBA(16, 20, 32, 185));
    let _ = canvas.fill_rect(plate);
    canvas.set_draw_color(Color::RGBA(120, 140, 180, 175));
    let _ = canvas.draw_rect(plate);

    font::draw_text_shadow(
        canvas,
        box_x + pad_x,
        box_y + pad_y,
        &text,
        Color::RGB(245, 248, 255),
        Color::RGBA(0, 0, 0, 180),
        scale,
    );
}

/// Draw the end-of-game summary card over the current frame, showing picked-up
/// and total counts for gold coins, secret exits, and capes alongside the total
/// run time and a per-level time breakdown.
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
    let title_y = py + 20;
    font::draw_text_shadow(
        canvas,
        title_x,
        title_y,
        title,
        Color::RGB(255, 225, 90),
        Color::RGBA(0, 0, 0, 190),
        title_scale,
    );

    // Top and bottom horizontal dividers
    let div_pad = 24;
    let top_div_y = title_y + font::line_height(title_scale) + 12;
    let bot_div_y = py + PANEL_H - 62;
    canvas.set_draw_color(Color::RGB(70, 82, 112));
    let _ = canvas.draw_line((px + div_pad, top_div_y), (px + PANEL_W - div_pad, top_div_y));
    let _ = canvas.draw_line((px + div_pad, bot_div_y), (px + PANEL_W - div_pad, bot_div_y));

    // Vertical divider separating collectibles/total time (left) from level breakdown (right)
    let split_x = px + 292;
    let _ = canvas.draw_line((split_x, top_div_y + 12), (split_x, bot_div_y - 12));

    // Left column: collectibles
    let left_x = px + 28;
    let rows = [
        (
            RowIcon::Tile(tiles::COIN),
            "GOLD COINS",
            summary.picked.gold_coins,
            summary.total.gold_coins,
        ),
        (
            RowIcon::Tile(tiles::SECRET_EXIT_OPEN),
            "SECRET EXITS",
            summary.picked.secret_exits,
            summary.total.secret_exits,
        ),
        (
            RowIcon::Cape,
            "CAPES",
            summary.picked.capes,
            summary.total.capes,
        ),
    ];

    let first_collectible_y = top_div_y + 24;
    let label_x = left_x + ICON_SIZE + 16;

    for (idx, (icon, label, picked, total)) in rows.into_iter().enumerate() {
        let row_y = first_collectible_y + idx as i32 * COLLECTIBLE_ROW_STEP;
        let icon_dst = Rect::new(left_x, row_y, ICON_SIZE as u32, ICON_SIZE as u32);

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

        font::draw_text(
            canvas,
            label_x,
            row_y,
            label,
            Color::RGB(170, 178, 200),
            1,
        );

        let count_text = format!("{} / {}", picked, total);
        let count_color = if total > 0 && picked >= total {
            Color::RGB(130, 235, 145)
        } else {
            Color::RGB(245, 245, 250)
        };
        font::draw_text_shadow(
            canvas,
            label_x,
            row_y + 15,
            &count_text,
            count_color,
            Color::RGBA(0, 0, 0, 170),
            2,
        );
    }

    // Left column: total time
    let time_div_y = first_collectible_y + 3 * COLLECTIBLE_ROW_STEP + 8;
    canvas.set_draw_color(Color::RGB(70, 82, 112));
    let _ = canvas.draw_line((left_x, time_div_y), (split_x - 20, time_div_y));

    font::draw_text(
        canvas,
        left_x,
        time_div_y + 16,
        "TOTAL TIME",
        Color::RGB(170, 178, 200),
        1,
    );
    let total_time_text = format_seconds(summary.total_time);
    font::draw_text_shadow(
        canvas,
        left_x,
        time_div_y + 34,
        &total_time_text,
        Color::RGB(255, 225, 90),
        Color::RGBA(0, 0, 0, 190),
        3,
    );

    // Right column: per-level time breakdown
    let right_x = split_x + 22;
    let right_edge = px + PANEL_W - 28;
    font::draw_text(
        canvas,
        right_x,
        top_div_y + 16,
        "LEVEL TIMES",
        Color::RGB(255, 225, 90),
        1,
    );

    let list_y = top_div_y + 38;
    let total_levels = summary.level_times.len();
    let show_count = if total_levels > MAX_BREAKDOWN_ROWS {
        MAX_BREAKDOWN_ROWS - 1
    } else {
        total_levels
    };

    for (idx, lt) in summary.level_times.iter().take(show_count).enumerate() {
        let row_y = list_y + idx as i32 * BREAKDOWN_ROW_STEP;
        let name = format!("{:>2}. {}", idx + 1, truncate_chars(&lt.name, 29));
        let time_str = format_seconds(lt.seconds);
        let time_x = right_edge - font::text_width(&time_str, 1);

        font::draw_text(
            canvas,
            right_x,
            row_y,
            &name,
            Color::RGB(220, 224, 236),
            1,
        );
        font::draw_text(
            canvas,
            time_x,
            row_y,
            &time_str,
            Color::RGB(175, 215, 255),
            1,
        );
    }

    if total_levels > show_count {
        let overflow_y = list_y + show_count as i32 * BREAKDOWN_ROW_STEP;
        let more = format!("... and {} more", total_levels - show_count);
        font::draw_text(
            canvas,
            right_x,
            overflow_y,
            &more,
            Color::RGB(155, 165, 185),
            1,
        );
    }

    // Footer controls prompt
    let replay_msg = "Press Space or Enter to play again";
    let replay_x = px + (PANEL_W - font::text_width(replay_msg, 1)) / 2;
    let replay_y = bot_div_y + 14;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_seconds_uses_one_decimal_place() {
        assert_eq!(format_seconds(0.0), "0.0s");
        assert_eq!(format_seconds(3.46), "3.5s");
        assert_eq!(format_seconds(125.12), "125.1s");
        assert_eq!(format_seconds(-1.0), "0.0s");
    }
}
