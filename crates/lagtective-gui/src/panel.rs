//! The panel beside the graph: the verdict, or the list of pings.

use eframe::egui::{self, Rect, Stroke, StrokeKind, Ui, pos2, vec2};
use jiff::Timestamp;

use crate::log::Log;
use crate::motion::Motion;
use crate::session::Session;
use crate::theme::Palette;
use crate::verdict::View;
use crate::widgets::{Segment, Segmented};

pub const HEADER: f32 = 56.0;
const RADIUS: f32 = 22.0;

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Tab {
    #[default]
    Verdict,
    Log,
}

#[derive(Default)]
pub struct Panel {
    pub tab: Tab,
    tabs: Segmented,
    pub log: Log,
    verdict: View,
    /// A moment that was asked for. Taken by whoever goes there.
    pub asked: Option<Timestamp>,
}

impl Panel {
    /// For a new session. The same half stays in front.
    pub fn restart(&mut self) {
        *self = Self {
            tab: self.tab,
            tabs: std::mem::take(&mut self.tabs),
            ..Self::default()
        };
    }

    /// `highlight` is the sample pointed at in the graph, or the mark. Returns
    /// the one pointed at here.
    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        session: &Session,
        arrived: usize,
        highlight: Option<usize>,
        highlight_mark: Option<usize>,
        palette: &Palette,
        motion: &Motion,
    ) -> Option<usize> {
        let shadow = egui::Shadow {
            offset: [0, 6],
            blur: 28,
            spread: 0,
            color: palette.shadow,
        };
        ui.painter().add(shadow.as_shape(rect, RADIUS));
        let border = Stroke::new(1.0, palette.hairline);
        let painter = ui.painter();
        painter.rect(rect, RADIUS, palette.raised, border, StrokeKind::Inside);

        let tabs = Rect::from_min_size(rect.min + vec2(14.0, 14.0), vec2(148.0, 32.0));
        let segments = [Segment::Text("Verdict"), Segment::Text("Log")];
        let selected = Some(usize::from(self.tab == Tab::Log));
        let picked = self
            .tabs
            .show(ui, tabs, "panel", &segments, selected, palette, motion);
        if let Some(picked) = picked {
            self.tab = [Tab::Verdict, Tab::Log][picked];
            ui.request_repaint();
        }
        if self.tab == Tab::Log {
            return self.log.show(
                ui,
                rect,
                session,
                arrived,
                highlight,
                highlight_mark,
                palette,
                motion,
            );
        }
        self.log.over_mark = None;
        let below = Rect::from_min_max(
            pos2(rect.left(), rect.top() + HEADER + 4.0),
            pos2(rect.right(), rect.bottom() - 10.0),
        );
        self.asked = self.verdict.show(ui, below, session, palette);
        None
    }
}
