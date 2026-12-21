//! The mouse: press, drag and release in physical pixels.
//!
//! The pointer is hit-tested here, against the same layout the picture was
//! drawn from, the way the terminal's `Surface::hit` does. Slint reports where
//! the pointer is and nothing about clicks in a row, so counting them is ours.

use std::time::{Duration, Instant};

use cosmic_text::{Action, Cursor, Edit, Selection};

use super::TextEditor;

/// Presses closer in time than this, and close in space, are one multi-click.
const MULTI_CLICK: Duration = Duration::from_millis(450);

/// How far, in logical pixels, a second press may land from the first.
const MULTI_CLICK_REACH: f32 = 4.0;

/// Counts presses in a row: one, two (a word), three (a line), then one again.
#[derive(Default)]
pub struct ClickTracker {
    last: Option<(Instant, f32, f32)>,
    count: u8,
}

impl ClickTracker {
    pub fn register(&mut self, now: Instant, x: f32, y: f32, scale: f32) -> u8 {
        let reach = MULTI_CLICK_REACH * scale;
        let continues = self.last.is_some_and(|(at, lx, ly)| {
            now.saturating_duration_since(at) <= MULTI_CLICK
                && (x - lx).abs() <= reach
                && (y - ly).abs() <= reach
        });
        self.count = if continues && self.count < 3 {
            self.count + 1
        } else {
            1
        };
        self.last = Some((now, x, y));
        self.count
    }
}

impl TextEditor {
    /// A button went down at `(x, y)`, physical pixels from the text's origin.
    /// With `shift` the selection grows from where the cursor was.
    pub fn press(&mut self, x: f32, y: f32, shift: bool, now: Instant) {
        self.history.break_group();
        let clicks = self.clicks.register(now, x, y, self.scale);
        self.dragging = true;
        let (x, y) = (x as i32, y as i32);

        match clicks {
            2 => self.act(Action::DoubleClick { x, y }),
            3 => self.act(Action::TripleClick { x, y }),
            _ if shift => {
                let anchor = self.selection_anchor();
                self.act(Action::Click { x, y });
                let ed = self.live();
                if ed.cursor() != anchor {
                    ed.set_selection(Selection::Normal(anchor));
                }
            }
            _ => self.act(Action::Click { x, y }),
        }
    }

    /// The pointer moved with the button held.
    ///
    /// Past the top or bottom edge the text scrolls by the overshoot, so a drag
    /// reaches lines that are off screen. It scrolls when the pointer moves, not
    /// on a timer: holding still outside the area does not keep scrolling.
    pub fn drag(&mut self, x: f32, y: f32) {
        if !self.dragging {
            return;
        }
        let bottom = self.height.saturating_sub(1) as f32;
        let overshoot = if y < 0.0 {
            y
        } else if y > bottom {
            y - bottom
        } else {
            0.0
        };
        if overshoot != 0.0 {
            self.act(Action::Scroll {
                pixels: overshoot / 2.0,
            });
        }
        let x = x.clamp(0.0, self.width.saturating_sub(1) as f32);
        let y = y.clamp(0.0, bottom);
        self.act(Action::Drag {
            x: x as i32,
            y: y as i32,
        });
    }

    /// The button came up.
    pub fn release(&mut self) {
        self.dragging = false;
    }

    /// The fixed end of the selection, or the cursor when nothing is selected.
    fn selection_anchor(&mut self) -> Cursor {
        let ed = self.live();
        let cursor = ed.cursor();
        match ed.selection() {
            Selection::None => cursor,
            Selection::Normal(anchor) => anchor,
            Selection::Word(_) | Selection::Line(_) => ed
                .selection_bounds()
                .map(|(start, end)| if cursor == end { start } else { end })
                .unwrap_or(cursor),
        }
    }
}
