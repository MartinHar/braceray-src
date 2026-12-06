//! App-wide keyboard shortcuts and file drag & drop.

use std::path::PathBuf;

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};

use super::BracerayApp;
use crate::theme;
use crate::ui::Action;
use crate::ui::bookmarks::BookmarkAction;

impl BracerayApp {
    pub(super) fn keyboard(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let open = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
        let close = KeyboardShortcut::new(Modifiers::COMMAND, Key::W);
        let goto = KeyboardShortcut::new(Modifiers::COMMAND, Key::L);
        let mac = ctx.os() == egui::os::OperatingSystem::Mac;
        let debug = [
            KeyboardShortcut::new(Modifiers::CTRL | Modifiers::SHIFT, Key::D),
            KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::D),
        ];
        // Esc leaves the Settings page (unless a field or popup has it).
        if self.show_settings
            && !ctx.egui_wants_keyboard_input()
            && !egui::Popup::is_any_open(ctx)
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            actions.push(Action::ToggleSettings);
        }
        ctx.input_mut(|i| {
            if debug.iter().any(|d| i.consume_shortcut(d)) {
                self.frame_stats.open = !self.frame_stats.open;
            }
            if i.consume_shortcut(&open) {
                actions.push(Action::OpenDialog);
            }
            if i.consume_shortcut(&close) {
                if let Some(c) = self.compare_active {
                    actions.push(Action::CloseCompare(c));
                } else if !self.tabs.is_empty() {
                    actions.push(Action::Close(self.active));
                }
            }
            if i.consume_shortcut(&goto) {
                actions.push(Action::GoTo);
            }
            // Shift variants first: a pattern without Shift also matches with Shift.
            let cmd_shift = Modifiers::COMMAND | Modifiers::SHIFT;
            if i.consume_shortcut(&KeyboardShortcut::new(cmd_shift, Key::C)) {
                actions.push(Action::CopyPath(None));
            }
            if i.consume_shortcut(&KeyboardShortcut::new(cmd_shift, Key::F)) {
                actions.push(Action::ToggleResults);
            }
            if i.consume_shortcut(&KeyboardShortcut::new(cmd_shift, Key::B)) {
                actions.push(Action::Bookmark(BookmarkAction::TogglePanel));
            }
            if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::B)) {
                actions.push(Action::Bookmark(BookmarkAction::Toggle));
            }
            if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::SHIFT, Key::F2)) {
                actions.push(Action::Bookmark(BookmarkAction::Step(false)));
            }
            if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::NONE, Key::F2)) {
                actions.push(Action::Bookmark(BookmarkAction::Step(true)));
            }
            if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Num0)) {
                actions.push(Action::ToggleSidebar);
            }
            for mode in crate::ui::PaneMode::ALL {
                let key = crate::ui::pane_key(mode);
                if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, key)) {
                    actions.push(Action::SetPaneMode(mode));
                }
            }
            if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Num4)) {
                actions.push(Action::OpenTable(None));
            }
            if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::F)) {
                actions.push(Action::FocusSearch);
            }
            if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::SHIFT, Key::F3)) {
                actions.push(Action::SearchPrev);
            }
            if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::NONE, Key::F3)) {
                actions.push(Action::SearchNext);
            }
            if mac {
                let cmd = Modifiers::MAC_CMD;
                if i.consume_shortcut(&KeyboardShortcut::new(cmd | Modifiers::SHIFT, Key::G)) {
                    actions.push(Action::SearchPrev);
                }
                if i.consume_shortcut(&KeyboardShortcut::new(cmd, Key::G)) {
                    actions.push(Action::SearchNext);
                }
            }
        });
        let typing = ctx.egui_wants_keyboard_input();
        if !typing && let Some(view) = self.compare_active.and_then(|c| self.compares.get_mut(c)) {
            ctx.input_mut(|i| {
                if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::SHIFT, Key::F7)) {
                    view.step(false);
                }
                if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::NONE, Key::F7)) {
                    view.step(true);
                }
            });
        }
        let help = ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Text(t) if t == "?"))
        });
        if help && !typing {
            actions.push(Action::ToggleShortcuts);
        }
    }

    pub(super) fn drag_and_drop(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let (hovering, dropped) = ctx.input(|i| {
            let dropped: Vec<PathBuf> = i
                .raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect();
            (!i.raw.hovered_files.is_empty(), dropped)
        });
        let dropped = self.drop_on_compare(dropped);
        actions.extend(dropped.into_iter().map(Action::Open));
        // Files the OS asked us to open (macOS Finder, I-007).
        actions.extend(crate::open_requests::take().into_iter().map(Action::Open));
        if hovering {
            let rect = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("drop_zone"),
            ));
            let accent = theme::tokens_ctx(ctx).accent;
            painter.rect(
                rect.shrink(6.0),
                12.0,
                accent.gamma_multiply(0.12),
                egui::Stroke::new(2.0, accent),
                egui::StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                if self.compare_setup_shown() {
                    "Drop to compare"
                } else {
                    "Drop to open"
                },
                egui::FontId::proportional(28.0),
                accent,
            );
        }
    }
}
