//! The main window: a fixed-width window in two equal columns, with no scrolling.
//! Left: screen layout, this PC, other PCs. Right: settings and advanced.
//! Both columns end on the same line: the last card in the shorter column grows to meet
//! the taller one, and the window's height follows. Closing or minimizing it sends it
//! back to the tray. The look ("Midnight" dark, and a matching light theme) follows the
//! Windows setting.

use crate::activity::{self, Health};
use crate::config::{self, Config, Side};
use crate::devices::{self, Attached, Link};
use crate::net::{Cmd, NetHandle};
use crate::state::{NetView, PairingView, PeerView, Shared, Status, UpdateState};
use crate::{autostart, tray::TrayHandle};
use eframe::egui::{
    self, text::LayoutJob, Align, Align2, Color32, Context, FontFamily, FontId, Frame, Layout, Margin, Pos2, Rect,
    CornerRadius, Response, RichText, Sense, Stroke, StrokeKind, TextFormat, Ui, UiBuilder, Vec2, ViewportCommand,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

const RESCAN: Duration = Duration::from_secs(3);
/// "Codes match" can be clicked once the code has been on screen this long.
const CONFIRM_DELAY: Duration = Duration::from_millis(1500);
/// Space around the window's content.
const MARGIN: f32 = 18.0;
/// Space between the two columns, and between cards in a column.
const COLUMN_GAP: f32 = 14.0;
const CARD_GAP: f32 = 12.0;
/// Inside a card.
const CARD_PADDING: f32 = 14.0;
/// The width of a framed box's border, which egui counts in the box's size: framed boxes
/// take it off their padding.
const BORDER: i8 = 1;
/// Height of buttons and dropdowns that sit side by side.
const CONTROL_HEIGHT: f32 = 30.0;
/// One row in the Other PCs list, and the space between rows.
const ROW_HEIGHT: f32 = 50.0;
const ROW_GAP: f32 = 6.0;
/// The round scroll arrows over the list of PCs, when there are more than fit: their size,
/// their distance from the list's edge, and the fade under them.
const ARROW_SIZE: f32 = 34.0;
const ARROW_GAP: f32 = 4.0;
const FADE: f32 = 56.0;
/// Rows the Other PCs list asks room for before it scrolls.
const MIN_ROWS: usize = 3;
/// Room under the rows for the "more PCs show up here" note.
const FILLER: f32 = 96.0;
/// The hint line at the bottom of the Other PCs card.
const LIST_FOOTER: f32 = 30.0;
/// Screen cards in the layout.
const SCREEN_W: f32 = 118.0;
const SCREEN_H: f32 = 84.0;
const LINK_GAP: f32 = 14.0;
/// Space above the row of screens for the Server badge.
const BADGE_ROOM: f32 = 10.0;

// Icons from the Tabler icon font (assets/fonts, MIT license).
const I_KEYBOARD: &str = "\u{ebd6}";
const I_LAYOUT: &str = "\u{ead4}";
const I_LAPTOP: &str = "\u{eb64}";
const I_DESKTOP: &str = "\u{ea89}";
const I_DEVICES: &str = "\u{eb87}";
const I_ADJUST: &str = "\u{ec38}";
const I_TOOL: &str = "\u{eb40}";
const I_WIFI: &str = "\u{eb52}";
const I_DEVICES_PLUS: &str = "\u{f8f2}";
const I_REFRESH: &str = "\u{eb13}";
const I_COPY: &str = "\u{ea7a}";
const I_PAUSE: &str = "\u{ed45}";
const I_PLAY: &str = "\u{ed46}";
const I_GITHUB: &str = "\u{ec1c}";
const I_TRASH: &str = "\u{eb41}";
const I_LEFT: &str = "\u{ea60}";
const I_RIGHT: &str = "\u{ea61}";
const I_UP: &str = "\u{ea62}";
const I_DOWN: &str = "\u{ea5f}";
const I_DOWNLOAD: &str = "\u{ea96}";
const I_ALERT: &str = "\u{ea05}";
const I_RESTART: &str = "\u{eb15}";

/// The colors of one theme.
#[derive(Clone, Copy)]
struct Pal {
    /// Window background.
    bg: Color32,
    /// Cards.
    card: Color32,
    /// Things on a card: screens, rows, panels.
    raise: Color32,
    /// Those under the mouse.
    hov: Color32,
    line: Color32,
    line2: Color32,
    /// Text: main, secondary, quiet.
    tx: Color32,
    tx2: Color32,
    tx3: Color32,
    /// The one accent, its text shade, and two tints of it on a card.
    ac: Color32,
    act: Color32,
    acbg: Color32,
    acbg2: Color32,
    ok: Color32,
    wa: Color32,
    bad: Color32,
    /// A switch that is off, the empty part of the slider.
    off: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

const MIDNIGHT: Pal = Pal {
    bg: rgb(14, 16, 20),
    card: rgb(22, 26, 33),
    raise: rgb(29, 34, 43),
    hov: rgb(37, 43, 54),
    line: rgb(38, 44, 55),
    line2: rgb(53, 61, 75),
    tx: rgb(232, 236, 242),
    tx2: rgb(154, 164, 180),
    tx3: rgb(107, 117, 134),
    ac: rgb(79, 140, 255),
    act: rgb(156, 192, 255),
    acbg: rgb(29, 40, 60),
    acbg2: rgb(35, 51, 82),
    ok: rgb(63, 185, 80),
    wa: rgb(210, 153, 34),
    bad: rgb(248, 81, 73),
    off: rgb(43, 49, 60),
};

const LIGHT: Pal = Pal {
    bg: rgb(243, 245, 248),
    card: rgb(255, 255, 255),
    raise: rgb(244, 246, 249),
    hov: rgb(234, 238, 244),
    line: rgb(227, 231, 238),
    line2: rgb(207, 214, 224),
    tx: rgb(21, 26, 34),
    tx2: rgb(91, 101, 118),
    tx3: rgb(138, 147, 163),
    ac: rgb(47, 111, 232),
    act: rgb(31, 86, 194),
    acbg: rgb(236, 242, 253),
    acbg2: rgb(222, 233, 251),
    ok: rgb(26, 127, 55),
    wa: rgb(154, 103, 0),
    bad: rgb(207, 34, 46),
    off: rgb(213, 219, 228),
};

fn pal(ui: &Ui) -> Pal {
    if ui.visuals().dark_mode {
        MIDNIGHT
    } else {
        LIGHT
    }
}

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

pub struct App {
    cfg: Config,
    saved: Config,
    shared: Arc<Shared>,
    tray: TrayHandle,
    attached: Attached,
    last_scan: Instant,
    error: Option<String>,
    /// Frames spent fitting the height while the window opens invisibly.
    fit_frames: u32,
    net: NetHandle,
    /// The network state for this frame.
    view: NetView,
    /// "Forget" was clicked once for this PC; waiting for the second click.
    confirm_forget: Option<String>,
    /// The pairing code on screen and since when (for `CONFIRM_DELAY`).
    code_shown: Option<(String, String, Instant)>,
    /// The "share my keyboard and mouse" value last told to the network side.
    sent_sharing: Option<bool>,
    /// Each column's height without growing, measured last frame. The shorter column's
    /// last card grows by the difference.
    left_natural: f32,
    right_natural: f32,
    /// First row shown in the Other PCs list.
    first_peer: usize,
    /// The height a pairing request or notice took at the top of the Other PCs list last
    /// frame. It's drawn in the list's room, so the room only grows if it can't fit.
    list_top: f32,
    /// The full screen layout, popped out over its card while the mouse is on it.
    map: MapState,
}

/// The screen layout's pop-out: open, since when the mouse is on the card (it opens after
/// [`MAP_HOVER`]), where it was drawn last frame, and where its view has glided to.
#[derive(Default)]
struct MapState {
    open: bool,
    /// In egui's time (seconds), so the picture test can step through it.
    hover_since: Option<f64>,
    rect: Option<Rect>,
    pan: Option<Vec2>,
}

/// How long the mouse rests on the Screen layout card before the full layout pops out.
const MAP_HOVER: Duration = Duration::from_millis(250);
/// Room around the tiles inside the pop-out's view.
const MAP_PAD: f32 = 12.0;

/// The "server" badge on a screen card: the PC whose keyboard and mouse drive.
#[derive(Clone, Copy, PartialEq)]
enum Badge {
    /// Shares its keyboard and mouse; nobody is controlling anything right now.
    Server,
    /// Its keyboard and mouse are controlling another PC right now.
    InUse,
}

/// What a screen card shows.
#[derive(Clone)]
struct Card {
    /// None: an empty spot.
    name: Option<String>,
    sub: String,
    me: bool,
    online: bool,
    badge: Option<Badge>,
    /// Drawn as a laptop rather than a monitor.
    laptop: bool,
}

impl App {
    pub fn new(
        ctx: &Context,
        cfg: Config,
        shared: Arc<Shared>,
        tray: TrayHandle,
        net: NetHandle,
    ) -> Self {
        install_fonts(ctx);
        apply_theme(ctx);
        let mut cfg = cfg;
        let attached = if store_demo() {
            // Dev-only sample data for Store screenshots; never saved (`saved` matches).
            cfg.device_name = "Desk PC".into();
            cfg.share_input = None;
            cfg.start_at_login = false;
            cfg.edge_delay = false;
            cfg.clipboard_text = true;
            cfg.clipboard_images = true;
            cfg.send_files = true;
            cfg.layout.left = vec!["CREATORX".into()];
            cfg.layout.right = vec!["Office PC".into()];
            Attached { keyboards: vec![Link::Usb], mice: vec![Link::Usb], builtin_keyboard: false, builtin_pointer: false }
        } else {
            devices::scan()
        };
        Self {
            saved: cfg.clone(),
            cfg,
            shared,
            tray,
            attached,
            last_scan: Instant::now(),
            error: config::load_problem().or_else(autostart::error),
            fit_frames: 0,
            net,
            view: NetView::default(),
            confirm_forget: None,
            code_shown: None,
            sent_sharing: None,
            left_natural: 0.0,
            right_natural: 0.0,
            first_peer: 0,
            list_top: 0.0,
            map: MapState::default(),
        }
    }

    fn hide_instead_of_close(&self, ctx: &Context) {
        let (close, minimized) =
            ctx.input(|i| (i.viewport().close_requested(), i.viewport().minimized.unwrap_or(false)));
        // Hidden with a direct Windows call (see win::hide_main_window), so it goes back
        // to the tray every time, not only the first time.
        if close {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            crate::win::hide_main_window(true);
        } else if minimized {
            // Windows already animated it down to the taskbar.
            crate::win::hide_main_window(false);
        }
    }

    /// The app mark, the name, the status pill, and Pause on the right.
    fn header(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let status = if store_demo() { Status::Connected } else { self.shared.status() };
        let w = ui.available_width();
        ui.allocate_ui_with_layout(Vec2::new(w, 30.0), Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let (mark, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
            ui.painter().rect_filled(mark, 9.0, p.ac);
            ui.painter().text(mark.center(), Align2::CENTER_CENTER, I_KEYBOARD, icon_font(17.0), Color32::WHITE);
            ui.label(RichText::new("HomeKVM").font(semibold(18.0)).color(p.tx));
            status_pill(ui, status);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let paused = self.shared.paused();
                let (icon, text) = if paused { (I_PLAY, "Resume") } else { (I_PAUSE, "Pause") };
                if icon_button(ui, icon, text, 12.5).clicked() {
                    self.shared.set_paused(!paused);
                    self.tray.refresh();
                }
            });
        });
    }

    // ---- Left column ------------------------------------------------------------------

    /// Draws the column; `extra` is how much the last card grows. Returns the column's
    /// natural height (without the growing).
    fn left_column(&mut self, ui: &mut Ui, extra: f32) -> f32 {
        let top = ui.min_rect().top();
        self.layout_card(ui);
        ui.add_space(CARD_GAP - ui.spacing().item_spacing.y);
        self.this_pc_card(ui);
        ui.add_space(CARD_GAP - ui.spacing().item_spacing.y);
        self.devices_card(ui, extra);
        ui.min_rect().bottom() - top - extra
    }

    /// Who is the "server": while someone controls, only that PC; when idle, every
    /// connected PC that shares its keyboard and mouse.
    fn peer_card(&self, p: &PeerView, sub: String) -> Card {
        let controlling = self.view.controlling_id.as_deref();
        let controlled_by = self.view.controlled_by_id.as_deref();
        let idle = controlling.is_none() && controlled_by.is_none();
        let badge = if controlled_by == Some(p.id.as_str()) {
            Some(Badge::InUse)
        } else if idle && p.shares && p.connected {
            Some(Badge::Server)
        } else {
            None
        };
        let in_use = controlling == Some(p.id.as_str());
        let sub = match (in_use, p.connected) {
            (true, _) => "in use".to_string(),
            (false, true) => sub,
            (false, false) => format!("{sub} · offline"),
        };
        Card { name: Some(p.name.clone()), sub, me: false, online: p.connected, badge, laptop: false }
    }

    /// This PC's own screen card.
    fn me_card(&self, demo: bool) -> Card {
        let controlling = self.view.controlling_id.is_some();
        let controlled = self.view.controlled_by_id.is_some();
        let badge = if controlling {
            Some(Badge::InUse)
        } else if !controlled && (shares_input(&self.cfg, &self.attached) || demo) {
            Some(Badge::Server)
        } else {
            None
        };
        Card {
            name: Some(self.cfg.device_name.clone()),
            sub: if controlled { "in use".into() } else { "this PC".into() },
            me: true,
            online: true,
            badge,
            laptop: self.attached.builtin_keyboard && self.attached.builtin_pointer,
        }
    }

    /// A placed PC's card; `sub` says where it sits. One on a version before 0.13
    /// placed above or below says it needs updating (control never goes there).
    fn placed_card(&self, p: &PeerView, sub: String, vertical: bool) -> Card {
        if vertical && p.old_for_above_below {
            let mut card = self.peer_card(p, String::new());
            card.sub = "needs 0.13 there".into();
            return card;
        }
        self.peer_card(p, sub)
    }

    /// The Screen layout card: this PC with the PC next to it on the left and right, as
    /// always. Whatever doesn't fit that row (PCs above or below, more than one on a side)
    /// is named in a small hint, and the full layout pops out while the mouse is on the
    /// card ([`Self::layout_map`]). The card itself never changes size.
    fn layout_card(&mut self, ui: &mut Ui) {
        // The PCs on each side (paired only; the layout stores their IDs).
        let paired = |id: &String| self.view.peer(id).filter(|p| p.paired).cloned();
        let demo = store_demo();
        let sides: [Vec<PeerView>; 4] = if demo {
            // Dev-only preview for Store screenshots, never saved.
            demo::layout()
        } else {
            let l = &self.cfg.layout;
            [&l.left, &l.right, &l.above, &l.below].map(|list| list.iter().filter_map(paired).collect())
        };
        let [lefts, rights, aboves, belows] = &sides;
        let fits = aboves.is_empty() && belows.is_empty() && lefts.len() <= 1 && rights.len() <= 1;
        let hidden = hidden_text(&sides);

        let me = self.me_card(demo);
        let side_card = |list: &[PeerView], side: &str| -> Card {
            match list.first() {
                Some(p) => {
                    let sub = if list.len() > 1 { format!("{side} · +{} more", list.len() - 1) } else { side.to_string() };
                    self.peer_card(p, sub)
                }
                None => Card { name: None, sub: format!("{side} side empty"), me: false, online: false, badge: None, laptop: false },
            }
        };
        let left = side_card(lefts, "left");
        let right = side_card(rights, "right");

        let card_rect = ui
            .scope(|ui| {
                let hint = |ui: &mut Ui| {
                    if !fits {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| hint_pill(ui, &hidden));
                    }
                };
                card(ui, I_LAYOUT, "Screen layout", hint, |ui| {
                    let p = pal(ui);
                    let help = if fits {
                        "Place paired PCs on any side. The mouse crosses where they touch."
                    } else {
                        "Place paired PCs on any side. Hover here to see them all."
                    };
                    ui.label(RichText::new(help).size(12.0).color(p.tx2));
                    ui.add_space(6.0);
                    let full_w = ui.available_width();
                    let w = ((full_w - 2.0 * LINK_GAP) / 3.0).min(SCREEN_W);
                    let row_w = 3.0 * w + 2.0 * LINK_GAP;
                    let (area, _) = ui.allocate_exact_size(Vec2::new(full_w, BADGE_ROOM + SCREEN_H + 2.0), Sense::hover());
                    let x0 = area.center().x - row_w / 2.0;
                    let y = area.top() + BADGE_ROOM;
                    let at = |x: f32| Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, SCREEN_H));
                    let (left_r, me_r, right_r) = (at(x0), at(x0 + w + LINK_GAP), at(x0 + 2.0 * (w + LINK_GAP)));

                    // Short blue lines where the mouse crosses between screens.
                    let cy = me_r.center().y;
                    let link = Stroke::new(2.0_f32, p.ac);
                    if left.name.is_some() {
                        ui.painter().line_segment([Pos2::new(left_r.right() + 1.0, cy), Pos2::new(me_r.left() - 1.0, cy)], link);
                    }
                    if right.name.is_some() {
                        ui.painter().line_segment([Pos2::new(me_r.right() + 1.0, cy), Pos2::new(right_r.left() - 1.0, cy)], link);
                    }
                    screen_card(ui, left_r, &left, "left");
                    screen_card(ui, right_r, &right, "right");
                    screen_card(ui, me_r, &me, "me");
                });
            })
            .response
            .rect;
        self.layout_map(ui.ctx(), card_rect, &sides, fits, &me, &hidden);
    }

    /// The full screen layout over the card: every placed PC, each side a line going
    /// outward from this PC. It opens after the mouse rests on the card for
    /// [`MAP_HOVER`] and closes once the mouse is off both. Floating above the window's
    /// content, it never changes the window's size. When the layout is bigger than the
    /// pop-out, the view glides with the mouse (toward an edge to look that way, back to
    /// this PC when the mouse leaves it); otherwise it stands still.
    fn layout_map(&mut self, ctx: &Context, card_rect: Rect, sides: &[Vec<PeerView>; 4], fits: bool, me: &Card, hidden: &str) {
        let now = ctx.input(|i| i.time);
        let pointer = ctx.pointer_hover_pos();
        let over = |r: Option<Rect>| r.zip(pointer).is_some_and(|(r, p)| r.contains(p));
        if fits {
            self.map = MapState::default();
            return;
        }
        if self.map.open {
            if !over(Some(card_rect)) && !over(self.map.rect) {
                self.map = MapState::default();
            }
        } else if over(Some(card_rect)) {
            let since = *self.map.hover_since.get_or_insert(now);
            let waited = now - since;
            if waited >= MAP_HOVER.as_secs_f64() {
                self.map = MapState { open: true, ..Default::default() };
            } else {
                ctx.request_repaint_after(MAP_HOVER.saturating_sub(Duration::from_secs_f64(waited)));
            }
        } else {
            self.map.hover_since = None;
        }
        if !self.map.open {
            return;
        }

        // Every spot: (column, row) from this PC, and its card. An empty side shows its
        // empty spot next to this PC.
        let mut cells: Vec<(i32, i32, Card)> = vec![(0, 0, me.clone())];
        let places = [("left", -1, 0), ("right", 1, 0), ("above", 0, -1), ("below", 0, 1)];
        for (list, (side, dx, dy)) in sides.iter().zip(places) {
            if list.is_empty() {
                let empty = Card { name: None, sub: format!("{side} side empty"), me: false, online: false, badge: None, laptop: false };
                cells.push((dx, dy, empty));
            }
            for (i, pc) in list.iter().enumerate() {
                let sub = if list.len() > 1 { format!("{side} · {}", ordinal(i + 1)) } else { side.to_string() };
                let n = i as i32 + 1;
                cells.push((dx * n, dy * n, self.placed_card(pc, sub, dy != 0)));
            }
        }

        let shown = egui::Area::new(egui::Id::unique("layout-map"))
            .order(egui::Order::Foreground)
            .fixed_pos(card_rect.min)
            .show(ctx, |ui| {
                let p = pal(ui);
                Frame::NONE
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.ac))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin::same(CARD_PADDING as i8 - BORDER))
                    .shadow(egui::epaint::Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(90) })
                    .show(ui, |ui| {
                        let w = card_rect.width() - 2.0 * CARD_PADDING;
                        ui.set_width(w);
                        ui.allocate_ui_with_layout(Vec2::new(w, 20.0), Layout::left_to_right(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.label(RichText::new(I_LAYOUT).font(icon_font(16.0)).color(p.ac));
                            ui.label(RichText::new("Screen layout").font(semibold(13.0)).color(p.tx));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(hidden).size(11.5).color(p.tx3));
                            });
                        });
                        ui.add_space(8.0);
                        self.map_view(ui, &cells);
                    });
            });
        self.map.rect = Some(shown.response.rect);
    }

    /// The pop-out's view onto the layout (see [`Self::layout_map`]).
    fn map_view(&mut self, ui: &mut Ui, cells: &[(i32, i32, Card)]) {
        let p = pal(ui);
        let (w, h, gap) = (SCREEN_W, SCREEN_H, LINK_GAP);
        let (min_x, max_x) = cells.iter().fold((0, 0), |(a, b), c| (a.min(c.0), b.max(c.0)));
        let (min_y, max_y) = cells.iter().fold((0, 0), |(a, b), c| (a.min(c.1), b.max(c.1)));
        let span = |n: i32, size: f32| n as f32 * size + (n - 1) as f32 * gap + 2.0 * MAP_PAD;
        let content = Vec2::new(span(max_x - min_x + 1, w), span(max_y - min_y + 1, h));
        let view_size = Vec2::new(ui.available_width(), content.y.min(span(3, h)));
        let (view, _) = ui.allocate_exact_size(view_size, Sense::hover());
        let reach = (content - view_size).max(Vec2::ZERO);
        // Content at no glide: centered where it fits, from the left or top where it doesn't.
        let rest = Vec2::new(if reach.x > 0.0 { 0.0 } else { (view_size.x - content.x) / 2.0 }, 0.0);
        let spot = |gx: i32, gy: i32| {
            Vec2::new(MAP_PAD + (gx - min_x) as f32 * (w + gap), MAP_PAD + (gy - min_y) as f32 * (h + gap) + BADGE_ROOM / 2.0)
        };
        // Glide: home has this PC in the middle; the mouse in the view looks around.
        let me_center = spot(0, 0) + Vec2::new(w, h) / 2.0;
        let home = (me_center - view_size / 2.0).clamp(Vec2::ZERO, reach);
        let target = match ui.ctx().pointer_hover_pos().filter(|pos| view.contains(*pos)) {
            Some(pos) => {
                // The outer fifth of each side reaches the far end.
                const EDGE: f32 = 0.18;
                let f = |v: f32, n: f32| ((v / n - EDGE) / (1.0 - 2.0 * EDGE)).clamp(0.0, 1.0);
                let at = pos - view.min;
                Vec2::new(reach.x * f(at.x, view_size.x), reach.y * f(at.y, view_size.y))
            }
            None => home,
        };
        let mut pan = self.map.pan.unwrap_or(home);
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        let k = 1.0 - 0.88_f32.powf(dt * 60.0);
        pan += (target - pan) * k;
        if (target - pan).length() < 0.3 {
            pan = target;
        } else {
            ui.ctx().request_repaint();
        }
        self.map.pan = Some(pan);
        let origin = view.min + rest - pan;

        let mut inner = ui.new_child(UiBuilder::new().max_rect(view));
        inner.set_clip_rect(view.intersect(ui.clip_rect()));
        let rect_of = |gx: i32, gy: i32| Rect::from_min_size(origin + spot(gx, gy), Vec2::new(w, h));
        // Short blue lines where the mouse crosses, between neighbors in each line.
        let link = Stroke::new(2.0_f32, p.ac);
        let named = |gx: i32, gy: i32| cells.iter().any(|c| c.0 == gx && c.1 == gy && c.2.name.is_some());
        for (gx, gy, card) in cells {
            let (nx, ny) = (gx - gx.signum(), gy - gy.signum());
            if (*gx, *gy) == (0, 0) || card.name.is_none() || !named(nx, ny) {
                continue;
            }
            let (a, b) = (rect_of(*gx, *gy), rect_of(nx, ny));
            let seg = if *gy == 0 {
                let y = a.center().y;
                if *gx < 0 { [Pos2::new(a.right() + 1.0, y), Pos2::new(b.left() - 1.0, y)] } else { [Pos2::new(b.right() + 1.0, y), Pos2::new(a.left() - 1.0, y)] }
            } else {
                let x = a.center().x;
                if *gy < 0 { [Pos2::new(x, a.bottom() + 1.0), Pos2::new(x, b.top() - 1.0)] } else { [Pos2::new(x, b.bottom() + 1.0), Pos2::new(x, a.top() - 1.0)] }
            };
            inner.painter().line_segment(seg, link);
        }
        for (gx, gy, card) in cells {
            screen_card(&mut inner, rect_of(*gx, *gy), card, &format!("map {gx} {gy}"));
        }

        // Soft edges with an arrow where the layout goes on past the view.
        let more = [
            (pan.x > 1.0, Rect::from_min_size(view.min, Vec2::new(34.0, view.height())), I_LEFT),
            (pan.x < reach.x - 1.0, Rect::from_min_max(Pos2::new(view.right() - 34.0, view.top()), view.max), I_RIGHT),
            (pan.y > 1.0, Rect::from_min_size(view.min, Vec2::new(view.width(), 30.0)), I_UP),
            (pan.y < reach.y - 1.0, Rect::from_min_max(Pos2::new(view.left(), view.bottom() - 30.0), view.max), I_DOWN),
        ];
        for (i, (on, rect, icon)) in more.into_iter().enumerate() {
            if !on {
                continue;
            }
            fade_towards(ui, rect, p.card, i);
            let c = match i {
                0 => Pos2::new(rect.left() + 11.0, rect.center().y),
                1 => Pos2::new(rect.right() - 11.0, rect.center().y),
                2 => Pos2::new(rect.center().x, rect.top() + 11.0),
                _ => Pos2::new(rect.center().x, rect.bottom() - 11.0),
            };
            ui.painter().circle(c, 9.0, p.raise, Stroke::new(1.0_f32, p.line2));
            ui.painter().text(c, Align2::CENTER_CENTER, icon, icon_font(12.0), p.tx);
        }
        if reach != Vec2::ZERO {
            ui.add_space(4.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Move the mouse toward an edge to look that way").size(11.0).color(p.tx3));
            });
        }
    }

    fn this_pc_card(&mut self, ui: &mut Ui) {
        let suggested = self.attached.suggests_sharing();
        // Who's using this PC goes on the title line, so the card keeps its height.
        let used_by = self.view.controlled_by.clone();
        let right = |ui: &mut Ui| {
            let Some(name) = used_by else { return };
            let p = pal(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add(egui::Label::new(RichText::new(format!("{name} is using this PC")).size(11.0).color(p.tx2)).truncate())
                    .on_hover_text("Move this PC's mouse to take it back.");
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.5, p.wa);
            });
        };
        card(ui, I_LAPTOP, "This PC", right, |ui| {
            let p = pal(ui);
            let w = ui.available_width();
            ui.allocate_ui_with_layout(Vec2::new(w, CONTROL_HEIGHT), Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.label(RichText::new("Name").color(p.tx));
                ui.add(
                    egui::TextEdit::singleline(&mut self.cfg.device_name)
                        .margin(Margin::symmetric(10, 5))
                        .text_color(p.tx)
                        .desired_width(f32::INFINITY),
                );
            });
            ui.label(RichText::new(describe(&self.attached)).size(12.0).color(p.tx2));

            if !crate::input::available() && !store_demo() {
                // Built with --no-default-features: no global keyboard and mouse hooks.
                ui.label(RichText::new("Keyboard and mouse sharing isn't included in this build.").size(12.0).color(p.tx2));
                return;
            }
            let mut share = self.cfg.share_input.unwrap_or(suggested);
            let hint = match (self.cfg.share_input, suggested) {
                (None, true) => "Suggested: an external keyboard or mouse is plugged in".to_string(),
                (None, false) => "Suggested off: only the built-in keyboard and touchpad were found".to_string(),
                (Some(_), s) => format!("Set by you (suggested: {})", if s { "on" } else { "off" }),
            };
            if setting_row(ui, "Share my keyboard and mouse", &hint, &mut share) {
                self.cfg.share_input = Some(share);
            }
            if self.cfg.share_input.is_some() && link_button(ui, "Use the suggestion").clicked() {
                self.cfg.share_input = None;
            }
        });
    }

    /// The last card on the left: grows by `extra`, which goes to the space under the rows.
    fn devices_card(&mut self, ui: &mut Ui, extra: f32) {
        let view = self.view.clone();
        // Trusted PCs first, then PCs found on the network.
        let mut peers: Vec<&PeerView> = view.peers.iter().collect();
        peers.sort_by_key(|p| (!p.paired, !p.connected, p.name.to_lowercase()));
        let busy = view.pairing.is_some() || view.connecting.is_some();
        let count = peers.len();

        let right = |ui: &mut Ui| {
            let p = pal(ui);
            if count > 0 {
                count_chip(ui, count);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new("Looking on this network").size(11.0).color(p.tx3));
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.5, p.ac);
            });
        };
        card(ui, I_DEVICES, "Other PCs", right, |ui| {
            let p = pal(ui);
            // The room under the title never depends on how many PCs there are, or on a
            // pairing request or a notice, so the window keeps its size: those sit at the
            // top of the room, and the rows take what's left, then a note in the room
            // under them. With more PCs than fit, the rows take all of it between an up
            // and a down arrow, which scroll them (as does the mouse wheel).
            let step = ROW_HEIGHT + ROW_GAP;
            let wanted_rows = count.clamp(1, MIN_ROWS);
            let space = (wanted_rows as f32 * step - ROW_GAP + FILLER).max(self.list_top) + extra;
            let width = ui.available_width();
            let (room, _) = ui.allocate_exact_size(Vec2::new(width, space), Sense::hover());

            let mut top_ui = ui.new_child(UiBuilder::new().max_rect(room).layout(Layout::top_down(Align::Min)));
            top_ui.set_clip_rect(room.intersect(ui.clip_rect()));
            let mut on_top = true;
            if let Some(pairing) = &view.pairing {
                self.pairing_box(&mut top_ui, pairing);
            } else if let Some(id) = &view.connecting {
                let name = view.peer(id).map(|p| p.name.as_str()).unwrap_or("the other PC");
                top_ui.label(RichText::new(format!("Connecting to {name}…")).color(p.tx2));
            } else {
                on_top = view.notice.is_some();
            }
            if let Some(notice) = &view.notice {
                top_ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(notice).size(12.0).color(p.wa));
                    if link_button(ui, "Dismiss").clicked() {
                        self.net.send(Cmd::ClearNotice);
                    }
                });
            }
            let height = if on_top { top_ui.min_rect().height() } else { 0.0 };
            if (height - self.list_top).abs() > 0.5 {
                self.list_top = height;
                ui.ctx().request_repaint();
            }
            let top = if on_top { height + ROW_GAP } else { 0.0 };

            let area = Rect::from_min_max(Pos2::new(room.left(), (room.top() + top).min(room.bottom())), room.max);
            let space = area.height();
            let with_note = ((space - FILLER + ROW_GAP) / step).floor().max(0.0) as usize;
            // How many whole rows fit in the room.
            let fits = (((space + ROW_GAP) / step).floor().max(1.0)) as usize;
            let scrolls = space >= ROW_HEIGHT && count > with_note && count > fits;
            let (shown, up, down) = if space < ROW_HEIGHT {
                // A pairing request took the room: no rows under it.
                (0, false, false)
            } else if !scrolls {
                self.first_peer = 0;
                (count, false, false)
            } else {
                // More PCs than fit: the rows fill the whole room, the last one cut off at
                // the bottom, and a round arrow floats over the faded edge.
                let last = count - fits;
                if ui.rect_contains_pointer(area) {
                    let wheel: f32 = ui.input(|i| {
                        i.events.iter().filter_map(|e| if let egui::Event::MouseWheel { delta, .. } = e { Some(delta.y) } else { None }).sum()
                    });
                    if wheel < 0.0 {
                        self.first_peer += 1;
                    } else if wheel > 0.0 {
                        self.first_peer = self.first_peer.saturating_sub(1);
                    }
                }
                self.first_peer = self.first_peer.min(last);
                let visible = ((space / step).ceil() as usize).min(count - self.first_peer);
                (visible, self.first_peer > 0, self.first_peer < last)
            };
            // The rows are clipped to the room, so a cut-off row can't be clicked outside it.
            let mut rows_ui = ui.new_child(UiBuilder::new().max_rect(area));
            rows_ui.set_clip_rect(area.intersect(ui.clip_rect()));
            for (k, peer) in peers.iter().skip(self.first_peer).take(shown).enumerate() {
                let row = Rect::from_min_size(Pos2::new(area.left(), area.top() + k as f32 * step), Vec2::new(width, ROW_HEIGHT));
                self.peer_row(&mut rows_ui, row, peer, busy);
            }
            if scrolls {
                let x = area.center().x;
                if up {
                    fade(ui, Rect::from_min_size(area.min, Vec2::new(width, FADE)), p.card, true);
                    let center = Pos2::new(x, area.top() + ARROW_GAP + ARROW_SIZE / 2.0);
                    if floating_arrow(ui, center, I_UP, "scroll-up", "Scroll up to see more") {
                        self.first_peer -= 1;
                    }
                }
                if down {
                    fade(ui, Rect::from_min_max(Pos2::new(area.left(), area.bottom() - FADE), area.max), p.card, false);
                    let center = Pos2::new(x, area.bottom() - ARROW_GAP - ARROW_SIZE / 2.0);
                    if floating_arrow(ui, center, I_DOWN, "scroll-down", "Scroll down to see more") {
                        self.first_peer += 1;
                    }
                }
            } else {
                // The note sits in the middle of the room under the rows.
                let used = if shown == 0 { 0.0 } else { shown as f32 * step };
                let room = Rect::from_min_max(Pos2::new(area.left(), area.top() + used), area.max);
                if room.height() >= 60.0 {
                    let text = if count == 0 {
                        "No other PCs found yet"
                    } else {
                        "More PCs show up here as soon as HomeKVM starts on them."
                    };
                    let c = room.center();
                    ui.painter().text(Pos2::new(c.x, c.y - 12.0), Align2::CENTER_CENTER, I_DEVICES_PLUS, icon_font(26.0), p.line2);
                    ui.painter().text(Pos2::new(c.x, c.y + 14.0), Align2::CENTER_CENTER, text, FontId::proportional(12.0), p.tx3);
                }
            }

            // The hint at the bottom, under a hairline.
            let (foot, _) = ui.allocate_exact_size(Vec2::new(width, LIST_FOOTER - ui.spacing().item_spacing.y), Sense::hover());
            ui.painter().hline(foot.x_range(), foot.top(), Stroke::new(1.0_f32, p.line));
            let y = foot.center().y + 3.0;
            ui.painter().text(Pos2::new(foot.left() + 2.0, y), Align2::LEFT_CENTER, I_WIFI, icon_font(14.0), p.tx3);
            ui.painter().text(
                Pos2::new(foot.left() + 22.0, y),
                Align2::LEFT_CENTER,
                "Open HomeKVM on another PC on this network to add it here.",
                FontId::proportional(11.0),
                p.tx3,
            );
        });
    }

    fn pairing_box(&mut self, ui: &mut Ui, pairing: &PairingView) {
        let p = pal(ui);
        Frame::NONE
            .fill(p.acbg)
            .stroke(Stroke::new(1.0_f32, p.ac))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12 - BORDER))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // The name and the ID share a line, so the box fits in the list's room.
                let w = ui.available_width();
                ui.allocate_ui_with_layout(Vec2::new(w, 18.0), Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(pairing.short_id.as_str()).size(11.0).monospace().color(p.tx3));
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let title = RichText::new(format!("Pairing with {}", pairing.name)).font(semibold(13.0)).color(p.tx);
                        ui.add(egui::Label::new(title).truncate()).on_hover_text(format!("{} · ID {}", pairing.name, pairing.short_id));
                    });
                });
                // "Codes match" works only after the code has been on screen for a moment,
                // so a click meant for something else can't trust a PC by accident.
                let shown_for = match (&pairing.code, &self.code_shown) {
                    (Some(code), Some((id, c, at))) if *id == pairing.id && c == code => at.elapsed(),
                    (Some(code), _) => {
                        self.code_shown = Some((pairing.id.clone(), code.clone(), Instant::now()));
                        Duration::ZERO
                    }
                    (None, _) => Duration::ZERO,
                };
                match &pairing.code {
                    Some(code) => {
                        ui.label(RichText::new("Check that both PCs show the same code.").size(12.0).color(p.tx2));
                        ui.label(RichText::new(code).size(28.0).monospace().color(p.tx));
                    }
                    None => {
                        let me = &self.cfg.device_name;
                        let text = if pairing.incoming {
                            format!("Waiting for {}…", pairing.name)
                        } else {
                            format!("On {}, click Pair next to {me}. The code shows on both PCs.", pairing.name)
                        };
                        ui.label(RichText::new(text).size(12.0).color(p.tx2));
                    }
                }
                let armed = shown_for >= CONFIRM_DELAY;
                if pairing.code.is_some() && !armed {
                    ui.ctx().request_repaint_after(CONFIRM_DELAY - shown_for);
                }
                ui.horizontal(|ui| {
                    if pairing.confirmed {
                        ui.label(RichText::new(format!("Waiting for {} to confirm…", pairing.name)).size(12.0).color(p.tx2));
                    } else if pairing.code.is_some() {
                        let clicked = ui
                            .add_enabled_ui(armed, |ui| primary_button(ui, "Codes match — trust", Vec2::new(0.0, CONTROL_HEIGHT)))
                            .inner
                            .clicked();
                        if clicked {
                            self.net.send(Cmd::Confirm(pairing.id.clone(), true));
                        }
                    }
                    if ui.add(egui::Button::new("Cancel").min_size(Vec2::new(76.0, CONTROL_HEIGHT))).clicked() {
                        self.net.send(Cmd::Confirm(pairing.id.clone(), false));
                    }
                });
            });
    }

    /// One PC in the list: a device tile with a status dot, the name and status, and its
    /// controls on the right. Brighter under the mouse.
    fn peer_row(&mut self, ui: &mut Ui, row: Rect, peer: &PeerView, busy: bool) {
        let p = pal(ui);
        let (dot, status) = match (peer.paired, peer.connected) {
            (true, _) if peer.untrusted_back => (p.bad, "Doesn't trust this PC · Forget it, then pair".to_string()),
            (true, true) => (p.ok, "Connected".to_string()),
            (true, false) if peer.found => (p.wa, "Paired · reconnecting…".to_string()),
            (true, false) => (p.tx3, "Paired · offline".to_string()),
            (false, _) if peer.wants_to_pair => (p.ac, "Wants to pair · click Pair to go on".to_string()),
            (false, _) => (p.wa, "Found on the network".to_string()),
        };
        let status = match &peer.addr {
            Some(a) => format!("{status} · {a}"),
            None => status,
        };
        let hovered = ui.rect_contains_pointer(row);
        let painter = ui.painter().clone();
        let border = if hovered { Stroke::new(1.0_f32, p.line2) } else { Stroke::NONE };
        painter.rect(row, 10.0, if hovered { p.hov } else { p.raise }, border, StrokeKind::Middle);

        let tile = Rect::from_min_size(Pos2::new(row.left() + 10.0, row.center().y - 17.0), Vec2::splat(34.0));
        painter.rect_filled(tile, 10.0, p.card);
        painter.text(tile.center(), Align2::CENTER_CENTER, I_DESKTOP, icon_font(18.0), if hovered { p.tx } else { p.tx2 });
        painter.circle(Pos2::new(tile.right() - 3.0, tile.bottom() - 3.0), 5.0, dot, Stroke::new(2.0_f32, if hovered { p.hov } else { p.raise }));

        let confirming = self.confirm_forget.as_deref() == Some(peer.id.as_str());
        let gap = 6.0;
        let actions_w = if !peer.paired {
            84.0
        } else if confirming {
            2.0 * 76.0 + gap
        } else {
            92.0 + gap + CONTROL_HEIGHT
        };
        let actions = Rect::from_min_max(
            Pos2::new(row.right() - 10.0 - actions_w, row.top()),
            Pos2::new(row.right() - 10.0, row.bottom()),
        );
        let text_x = tile.right() + 10.0;
        let text_w = (actions.left() - 8.0 - text_x).max(20.0);
        let (name, size) = fit(ui, &peer.name, text_w, 13.0, semibold);
        painter.text(Pos2::new(text_x, row.center().y - 8.0), Align2::LEFT_CENTER, name, semibold(size), p.tx);
        let (status, _) = fit(ui, &status, text_w, 11.0, FontId::proportional);
        painter.text(Pos2::new(text_x, row.center().y + 9.0), Align2::LEFT_CENTER, status, FontId::proportional(11.0), p.tx2);

        let mut actions_ui = ui.new_child(UiBuilder::new().max_rect(actions).layout(Layout::right_to_left(Align::Center)));
        let ui = &mut actions_ui;
        ui.spacing_mut().item_spacing.x = gap;
        ui.spacing_mut().interact_size.y = CONTROL_HEIGHT;
        let size = Vec2::new(76.0, CONTROL_HEIGHT);
        if !peer.paired {
            if ui.add_enabled_ui(!busy, |ui| primary_button(ui, "Pair", Vec2::new(84.0, CONTROL_HEIGHT))).inner.clicked() {
                self.net.send(Cmd::Pair(peer.id.clone()));
            }
        } else if confirming {
            // Second step: a solid red Forget next to a plain Keep.
            let forget = egui::Button::new(RichText::new("Forget").color(Color32::WHITE)).fill(p.bad).stroke(Stroke::NONE).min_size(size);
            if ui.add(forget).clicked() {
                self.net.send(Cmd::Forget(peer.id.clone()));
                self.cfg.layout.place(&peer.id, Side::NotPlaced);
                self.confirm_forget = None;
            }
            if ui.add(egui::Button::new("Keep").min_size(size)).clicked() {
                self.confirm_forget = None;
            }
        } else {
            if trash_button(ui, hovered) {
                self.confirm_forget = Some(peer.id.clone());
            }
            let mut side = self.cfg.layout.side_of(&peer.id);
            let before = side;
            egui::ComboBox::from_id_salt(("side", &peer.id))
                .width(92.0 - 2.0 * ui.spacing().button_padding.x)
                .selected_text(side.short())
                .show_ui(ui, |ui| {
                    for s in Side::ALL {
                        let usable = !(s.vertical() && peer.old_for_above_below);
                        ui.add_enabled_ui(usable, |ui| ui.selectable_value(&mut side, s, s.label()))
                            .response
                            .on_disabled_hover_text(format!("Update HomeKVM on {} to 0.13 or later to place it above or below.", peer.name));
                    }
                });
            if side != before {
                self.cfg.layout.place(&peer.id, side);
            }
        }
    }

    // ---- Right column -----------------------------------------------------------------

    /// Like `left_column`: `extra` goes into the Advanced card.
    fn right_column(&mut self, ui: &mut Ui, extra: f32) -> f32 {
        let top = ui.min_rect().top();
        self.settings_card(ui);
        ui.add_space(CARD_GAP - ui.spacing().item_spacing.y);
        self.advanced_card(ui, extra);
        ui.min_rect().bottom() - top - extra
    }

    fn settings_card(&mut self, ui: &mut Ui) {
        let login = if autostart::APPLIES || crate::win::is_packaged() || store_demo() {
            "Off until you turn it on"
        } else {
            "Dev build: not applied on this PC"
        };
        let c = &mut self.cfg;
        card(ui, I_ADJUST, "Settings", |_| {}, |ui| {
            let rows: [(&str, &str, &mut bool); 5] = [
                ("Share clipboard text", "Copy here, paste there", &mut c.clipboard_text),
                ("Share images", "Screenshots and copied pictures", &mut c.clipboard_images),
                ("Send copied files", "Files move only when you paste", &mut c.send_files),
                ("Start when I sign in", login, &mut c.start_at_login),
                ("Pause at the screen edge", "Wait 0.2 s before switching PCs", &mut c.edge_delay),
            ];
            for (k, (title, detail, on)) in rows.into_iter().enumerate() {
                // Start at sign-in is off until turned on: a soft blue panel points it out.
                let highlight = k == 3;
                let after_highlight = k == 4;
                if k > 0 && !highlight && !after_highlight {
                    let w = ui.available_width();
                    let (line, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
                    ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0_f32, pal(ui).line));
                }
                if highlight {
                    let p = pal(ui);
                    Frame::NONE
                        .fill(p.acbg)
                        .stroke(Stroke::new(1.0_f32, p.acbg2))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(10 - BORDER, 4 - BORDER))
                        .outer_margin(Margin::symmetric(-10, 0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            setting_row_tinted(ui, title, detail, on);
                        });
                } else {
                    setting_row(ui, title, detail, on);
                }
            }
        });
    }

    /// The last card on the right: grows by `extra`, which goes above Updates.
    fn advanced_card(&mut self, ui: &mut Ui, extra: f32) {
        let update = self.shared.update();
        let rows = diagnostics(&self.view);
        let c = &mut self.cfg;
        card(ui, I_TOOL, "Advanced", |_| {}, |ui| {
            let p = pal(ui);
            let w = ui.available_width();
            ui.allocate_ui_with_layout(Vec2::new(w, 24.0), Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.label(RichText::new("Paste as real files up to").color(p.tx));
                let value_w = 50.0;
                let slider_w = ui.available_width() - value_w - 10.0;
                slider(ui, &mut c.real_file_limit_mb, (10, 200), 10, slider_w);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("{} MB", c.real_file_limit_mb)).color(p.tx));
                });
            });
            ui.add_space(-4.0);
            ui.label(
                RichText::new("Smaller copies paste as real files in every app. Bigger copies stream straight into folders.")
                    .size(12.0)
                    .color(p.tx2),
            );
            ui.add_space(6.0);
            ui.allocate_ui_with_layout(Vec2::new(w, 24.0), Layout::left_to_right(Align::Center), |ui| {
                ui.label(RichText::new("Diagnostics").font(semibold(12.0)).color(p.tx2));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let copy = icon_button(ui, I_COPY, "Copy report", 11.0).on_hover_text("Copies these lines, to paste into a bug report");
                    if copy.clicked() {
                        ui.ctx().copy_text(report(&rows));
                    }
                });
            });
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                for (health, label, value) in &rows {
                    diag_row(ui, *health, label, value);
                }
            });
            ui.add_space(6.0 + extra);

            // Updates, at the end in its own panel.
            updates_panel(ui, &update);
        });
    }

    fn save_if_changed(&mut self) {
        if self.cfg == self.saved {
            return;
        }
        let mut errors = Vec::new();
        if self.cfg.start_at_login != self.saved.start_at_login {
            if let Err(e) = autostart::apply(self.cfg.start_at_login) {
                errors.push(format!("Couldn't change start at sign-in: {e}"));
            }
        }
        if self.cfg.device_name != self.saved.device_name {
            self.net.send(Cmd::Rename(self.cfg.device_name.clone()));
        }
        if self.cfg.layout != self.saved.layout {
            self.shared.set_layout(&self.cfg.layout);
            self.tray.refresh();
        }
        if let Err(e) = config::save(&self.cfg) {
            errors.push(format!("Couldn't save settings: {e}"));
        }
        self.error = (!errors.is_empty()).then(|| errors.join("\n"));
        self.saved = self.cfg.clone();
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        if crate::win::settle_startup() {
            ctx.request_repaint();
        }
        self.hide_instead_of_close(ctx);
        self.view = if store_demo() { demo::view() } else { self.shared.net() };
        // "Don't show this again" on an administrator-window notice: keep it.
        if crate::notice::take_turned_off() {
            self.cfg.admin_notice = false;
        }
        apply_settings(&self.cfg, &self.attached);
        // Tell paired PCs when this PC starts or stops sharing its keyboard and mouse.
        let sharing = shares_input(&self.cfg, &self.attached);
        if self.sent_sharing != Some(sharing) {
            self.net.send(Cmd::SetSharing(sharing));
            self.sent_sharing = Some(sharing);
        }

        if self.last_scan.elapsed() >= RESCAN && !store_demo() {
            self.attached = devices::scan();
            self.last_scan = Instant::now();
        }
        // Keep the device list and diagnostics fresh while the window is open.
        ctx.request_repaint_after(Duration::from_secs(1));

        let needed_height = self.panel(ui);

        // Fit the fixed-width window to its content so nothing is ever cut off,
        // whatever the text wrapping or display scaling.
        // The window opens invisible; it appears once the height is right (or after a
        // few frames at most, so it can never stay hidden).
        let current = ctx.input(|i| i.viewport().inner_rect.map(|r| r.height()));
        let fits = !current.is_some_and(|h| (h - needed_height).abs() > 1.0);
        if !fits {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(crate::WINDOW_WIDTH, needed_height)));
            ctx.request_repaint();
        }
        if crate::win::reveal_pending() {
            self.fit_frames += 1;
            // Wait for a frame at the final size to be drawn, so it never appears empty.
            if (fits && self.fit_frames >= 2) || self.fit_frames > 8 {
                crate::win::reveal();
                self.fit_frames = 0;
            } else {
                ctx.request_repaint();
            }
        }

        self.save_if_changed();
    }
}

impl App {
    /// The window's content; returns the height it needs.
    fn panel(&mut self, ui: &mut Ui) -> f32 {
        let ctx = &ui.ctx().clone();
        let mut needed_height = 0.0;
        egui::CentralPanel::default()
            .frame(Frame::central_panel(ui.style()).inner_margin(Margin::same(MARGIN as i8)))
            // No scrolling: the window's height follows its content (see below).
            .show(ui, |ui| {
                self.header(ui);
                ui.add_space(14.0 - ui.spacing().item_spacing.y);

                // Two equal columns that end on the same line: the shorter one's last
                // card grows by the difference measured last frame.
                let column_w = (ui.available_width() - COLUMN_GAP) / 2.0;
                let target = self.left_natural.max(self.right_natural);
                let (extra_l, extra_r) = ((target - self.left_natural).max(0.0), (target - self.right_natural).max(0.0));
                let (mut left, mut right) = (0.0, 0.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = COLUMN_GAP;
                    ui.allocate_ui_with_layout(Vec2::new(column_w, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(column_w);
                        left = self.left_column(ui, extra_l);
                    });
                    ui.allocate_ui_with_layout(Vec2::new(column_w, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(column_w);
                        right = self.right_column(ui, extra_r);
                    });
                });
                if (left - self.left_natural).abs() > 0.5 || (right - self.right_natural).abs() > 0.5 {
                    self.left_natural = left;
                    self.right_natural = right;
                    ctx.request_repaint();
                }

                if let Some(e) = &self.error {
                    ui.label(RichText::new(e).size(12.0).color(pal(ui).bad));
                }
                ui.add_space(14.0 - ui.spacing().item_spacing.y);
                footer(ui, &self.view.my_id);
                // The cursor sits just below the last widget, whatever the panel's size.
                let bottom = ui.cursor().min.y - ui.spacing().item_spacing.y;
                needed_height = (bottom + MARGIN).clamp(300.0, 1200.0);
            });
        needed_height
    }
}

/// This PC shares its keyboard and mouse (and the build can).
pub fn shares_input(cfg: &Config, attached: &Attached) -> bool {
    crate::input::available() && cfg.share_input.unwrap_or(attached.suggests_sharing())
}

/// Apply the sharing settings: keyboard and mouse hooks on or off, and which
/// clipboard kinds are shared.
pub fn apply_settings(cfg: &Config, attached: &Attached) {
    crate::input::set_enabled(cfg.share_input.unwrap_or(attached.suggests_sharing()));
    crate::input::set_edge_delay(cfg.edge_delay);
    crate::input::set_vertical_edges(!cfg.layout.above.is_empty(), !cfg.layout.below.is_empty());
    crate::notice::set_enabled(cfg.admin_notice);
    crate::clipboard::set_options(cfg.clipboard_text, cfg.clipboard_images, cfg.send_files, cfg.real_file_limit_mb);
}

/// Dev builds only: HOMEKVM_DEMO=store shows sample PCs, settings and diagnostics
/// everywhere, for Microsoft Store screenshots (no real names or addresses);
/// HOMEKVM_DEMO=store-pair adds a pairing request (store-pair-one: with only that PC
/// found), HOMEKVM_DEMO=store-used shows another PC
/// using this one, HOMEKVM_DEMO=store-many more PCs than fit in the list (store-many-N: N PCs). Release builds don't contain it.
fn store_demo() -> bool {
    demo::on()
}

#[cfg(debug_assertions)]
mod demo {
    use crate::activity::Health;
    use crate::state::{NetView, PairingView, PeerView};

    fn mode() -> &'static str {
        static MODE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        MODE.get_or_init(|| std::env::var("HOMEKVM_DEMO").unwrap_or_default())
    }

    pub fn on() -> bool {
        mode().starts_with("store")
    }

    /// The sample screen layout: left, right, above, below. HOMEKVM_DEMO=store-layout
    /// adds a PC above and a second one on each side, for the pop-out.
    pub fn layout() -> [Vec<PeerView>; 4] {
        let sample = |name: &str| PeerView { id: name.into(), name: name.into(), paired: true, connected: true, ..Default::default() };
        if mode() == "store-layout" {
            let offline = |name: &str| PeerView { connected: false, ..sample(name) };
            return [vec![sample("CREATORX"), offline("Lab PC")], vec![sample("Office PC"), offline("Studio PC")], vec![sample("Media PC")], Vec::new()];
        }
        [vec![sample("CREATORX")], vec![sample("Office PC")], Vec::new(), Vec::new()]
    }

    /// The sample network.
    pub fn view() -> NetView {
        let pc = |id: &str, paired: bool, addr: &str| PeerView {
            id: id.into(),
            name: id.into(),
            paired,
            connected: paired,
            found: true,
            shares: false,
            addr: Some(addr.into()),
            wants_to_pair: false,
            untrusted_back: false,
            old_for_above_below: false,
        };
        let mut peers = vec![pc("CREATORX", true, "192.168.1.24"), pc("Office PC", true, "192.168.1.31"), pc("Media PC", false, "192.168.1.40")];
        // store-many: 8 PCs; store-many-N: N PCs.
        if let Some(n) = mode().strip_prefix("store-many") {
            let total: usize = n.trim_start_matches('-').parse().unwrap_or(8);
            let more = ["Kids PC", "Studio", "Garage PC", "Den laptop", "Guest PC", "Attic PC", "Lab PC"];
            for (n, name) in more.iter().enumerate().take(total.saturating_sub(peers.len())) {
                peers.push(pc(name, false, &format!("192.168.1.{}", 50 + n)));
            }
        }
        // store-one and store-pair-one: only Media PC is found.
        if mode() == "store-one" || mode() == "store-pair-one" {
            peers.retain(|p| p.name == "Media PC");
        }
        NetView {
            my_id: "7F3A…C21B".into(),
            peers,
            pairing: mode().starts_with("store-pair").then(|| PairingView {
                id: "Media PC".into(),
                name: "Media PC".into(),
                short_id: "4E1D 92A7 0C3B F658".into(),
                code: Some("482 913".into()),
                incoming: true,
                confirmed: false,
            }),
            // store-used: Office PC is using this PC.
            controlled_by: (mode() == "store-used").then(|| "Office PC".into()),
            controlled_by_id: (mode() == "store-used").then(|| "Office PC".into()),
            ..Default::default()
        }
    }

    /// Sample Diagnostics lines.
    pub fn diagnostics() -> Vec<(Health, &'static str, String)> {
        vec![
            (Health::Ok, "Hooks", "keyboard on · mouse on".into()),
            (Health::Ok, "Keys", "captured 1,284 · sent 1,284 · received 0 · typed 0".into()),
            (Health::Ok, "Copy sent", "text 2.1 KB · 3 min ago".into()),
            (Health::Ok, "Copy got", "image 1920×1080 · just now".into()),
            (Health::Ok, "Files", "pasted 4 (86.2 MB) · sent 2 (12.4 MB) · 9 min ago".into()),
            (Health::Ok, "Link", "CREATORX, Office PC · encrypted".into()),
        ]
    }
}

#[cfg(not(debug_assertions))]
mod demo {
    use crate::activity::Health;
    use crate::state::{NetView, PeerView};

    pub fn on() -> bool {
        false
    }
    pub fn layout() -> [Vec<PeerView>; 4] {
        Default::default()
    }
    pub fn view() -> NetView {
        NetView::default()
    }
    pub fn diagnostics() -> Vec<(Health, &'static str, String)> {
        Vec::new()
    }
}

// ---- Theme ------------------------------------------------------------------------------

/// Windows' own Segoe UI (regular and semibold) when it's there, egui's fonts as the
/// fallback for other characters, and the small icon font built into the app.
fn install_fonts(ctx: &Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("icons".into(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/homekvm-icons.ttf"))));
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let load = |file: &str| std::fs::read(format!(r"{windir}\Fonts\{file}")).ok();
    let mut proportional = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if let Some(bytes) = load("segoeui.ttf") {
        fonts.font_data.insert("segoe".into(), Arc::new(egui::FontData::from_owned(bytes)));
        proportional.insert(0, "segoe".into());
    }
    let mut strong = proportional.clone();
    if let Some(bytes) = load("seguisb.ttf") {
        fonts.font_data.insert("segoe-semibold".into(), Arc::new(egui::FontData::from_owned(bytes)));
        strong.insert(0, "segoe-semibold".into());
    }
    fonts.families.insert(FontFamily::Proportional, proportional);
    fonts.families.insert(FontFamily::Name("semibold".into()), strong);
    fonts.families.insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
    ctx.set_fonts(fonts);
}

/// Both themes, and following the Windows light/dark setting. HOMEKVM_THEME=light or
/// dark picks one in dev builds (for screenshots).
fn apply_theme(ctx: &Context) {
    for (theme, p) in [(egui::Theme::Dark, MIDNIGHT), (egui::Theme::Light, LIGHT)] {
        ctx.style_mut_of(theme, |s| {
            s.spacing.item_spacing = egui::vec2(8.0, 8.0);
            s.spacing.button_padding = egui::vec2(12.0, 5.0);
            s.spacing.interact_size.y = CONTROL_HEIGHT;
            let v = &mut s.visuals;
            v.panel_fill = p.bg;
            v.window_fill = p.card;
            v.extreme_bg_color = p.bg;
            v.faint_bg_color = p.raise;
            v.window_stroke = Stroke::new(1.0_f32, p.line2);
            v.window_corner_radius = CornerRadius::same(10);
            v.menu_corner_radius = CornerRadius::same(10);
            v.selection.bg_fill = p.ac;
            v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
            v.hyperlink_color = p.ac;
            let w = &mut v.widgets;
            let look = |fill: Color32, stroke: Color32| egui::style::WidgetVisuals {
                bg_fill: fill,
                weak_bg_fill: fill,
                bg_stroke: Stroke::new(1.0_f32, stroke),
                corner_radius: CornerRadius::same(8),
                fg_stroke: Stroke::new(1.0_f32, p.tx),
                expansion: 0.0,
            };
            w.noninteractive = look(p.card, p.line);
            w.inactive = look(p.raise, p.line2);
            w.hovered = look(p.hov, p.tx3);
            w.active = look(p.hov, p.ac);
            w.open = look(p.hov, p.ac);
        });
    }
    let chosen = if cfg!(debug_assertions) { std::env::var("HOMEKVM_THEME").ok() } else { None };
    let theme = match chosen.as_deref() {
        Some("light") => egui::ThemePreference::Light,
        Some("dark") => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    };
    ctx.set_theme(theme);
}

// ---- Building blocks ----------------------------------------------------------------------

/// A card: an icon and a title on top (`right` adds to that line), then the content.
fn card<R>(ui: &mut Ui, icon: &str, title: &str, right: impl FnOnce(&mut Ui), body: impl FnOnce(&mut Ui) -> R) -> R {
    let p = pal(ui);
    Frame::NONE
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.line))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(CARD_PADDING as i8 - BORDER))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let w = ui.available_width();
            ui.allocate_ui_with_layout(Vec2::new(w, 20.0), Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new(icon).font(icon_font(16.0)).color(p.ac));
                ui.label(RichText::new(title).font(semibold(13.0)).color(p.tx));
                right(ui);
            });
            ui.add_space(2.0);
            body(ui)
        })
        .inner
}

/// The Updates panel: the same steps for the GitHub and Store versions. Checking spins
/// the icon; downloading shows progress; a downloaded update waits for "Restart to update".
fn updates_panel(ui: &mut Ui, state: &UpdateState) {
    let p = pal(ui);
    let packaged = crate::win::is_packaged();
    let current = env!("CARGO_PKG_VERSION");
    let source = if packaged { "Updated through the Microsoft Store" } else { "From GitHub Releases" };
    enum Action {
        Check(&'static str),
        Download,
        Restart,
        Waiting(&'static str),
        Nothing,
    }
    let (icon, color, spin, title, line1, line2, progress, action) = match state {
        UpdateState::Idle => (I_REFRESH, p.ac, false, "Updates", format!("Version {current}"), source.to_string(), None, Action::Check("Check now")),
        UpdateState::Checking => {
            let line2 = if packaged { "Checking the Microsoft Store…" } else { "Checking GitHub Releases…" };
            (I_REFRESH, p.ac, true, "Updates", format!("Version {current}"), line2.to_string(), None, Action::Waiting("Check now"))
        }
        UpdateState::UpToDate => {
            (I_REFRESH, p.ac, false, "Updates", format!("Version {current} · up to date"), source.to_string(), None, Action::Check("Check now"))
        }
        UpdateState::Available(v) => (
            I_DOWNLOAD,
            p.ok,
            false,
            "Update available",
            format!("Version {v} is ready in the Store"),
            "It installs when you restart".to_string(),
            None,
            Action::Download,
        ),
        UpdateState::Downloading { version, percent } => (
            I_DOWNLOAD,
            p.ac,
            false,
            "Downloading update",
            format!("Version {version} · {percent}%"),
            String::new(),
            Some(*percent),
            Action::Waiting("Restart to update"),
        ),
        UpdateState::Ready(v) => (
            I_DOWNLOAD,
            p.ok,
            false,
            "Update ready",
            format!("Version {v} is downloaded"),
            "It installs when you restart".to_string(),
            None,
            Action::Restart,
        ),
        UpdateState::Installing(v) => (
            I_DOWNLOAD,
            p.ac,
            true,
            "Installing update",
            format!("Version {v}"),
            "HomeKVM restarts by itself".to_string(),
            None,
            Action::Nothing,
        ),
        UpdateState::Failed(e) => {
            (I_ALERT, p.bad, false, "Updates", format!("Version {current}"), format!("Couldn't update: {e}"), None, Action::Check("Try again"))
        }
    };

    Frame::NONE
        .fill(p.raise)
        .stroke(Stroke::new(1.0_f32, p.line))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12 - BORDER, 9 - BORDER))
        .show(ui, |ui| {
            let w = ui.available_width();
            // As tall as the three lines of text, so the icon and button sit in the middle.
            let rows = ui.fonts_mut(|f| f.row_height(&FontId::proportional(13.0)) + 2.0 * f.row_height(&FontId::proportional(11.0)));
            ui.allocate_ui_with_layout(Vec2::new(w, rows.max(CONTROL_HEIGHT)), Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                update_icon(ui, icon, color, spin);
                // The button first (on the right), so the text gets the room that's left.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let size = Vec2::new(0.0, CONTROL_HEIGHT);
                    match action {
                        Action::Check(text) => {
                            if ui.add(egui::Button::new(text).min_size(size)).clicked() {
                                crate::update::check_now();
                            }
                        }
                        Action::Download => {
                            let button = egui::Button::new(icon_text(I_DOWNLOAD, "Download", 12.5, Color32::WHITE))
                                .fill(p.ac)
                                .stroke(Stroke::NONE)
                                .min_size(size);
                            if ui.add(button).clicked() {
                                crate::update::download_now();
                            }
                        }
                        Action::Restart => {
                            let button = egui::Button::new(icon_text(I_RESTART, "Restart to update", 12.5, Color32::WHITE))
                                .fill(p.ac)
                                .stroke(Stroke::NONE)
                                .min_size(size);
                            if ui.add(button).clicked() {
                                crate::update::install_now();
                            }
                        }
                        Action::Waiting(text) => {
                            ui.add_enabled(false, egui::Button::new(text).min_size(size));
                        }
                        Action::Nothing => {}
                    }
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(RichText::new(title).color(p.tx));
                        let line = |text: String, color: Color32| egui::Label::new(RichText::new(text).size(11.0).color(color)).truncate();
                        ui.add(line(line1, p.tx2));
                        match progress {
                            Some(percent) => progress_bar(ui, percent),
                            None => {
                                let color = if matches!(state, UpdateState::Failed(_)) { p.bad } else { p.tx2 };
                                ui.add(line(line2, color));
                            }
                        }
                    });
                });
            });
        });
}

/// The panel's icon; it spins while checking or installing.
fn update_icon(ui: &mut Ui, icon: &str, color: Color32, spin: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
    let galley = ui.painter().layout_no_wrap(icon.to_owned(), icon_font(18.0), color);
    if spin {
        let angle = (ui.input(|i| i.time) * std::f64::consts::TAU) as f32;
        let rotation = egui::emath::Rot2::from_angle(angle);
        let pos = rect.center() - rotation * (galley.size() / 2.0);
        ui.painter().add(egui::epaint::TextShape::new(pos, galley, color).with_angle(angle));
        ui.ctx().request_repaint();
    } else {
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    }
}

/// A thin accent bar for download progress.
fn progress_bar(ui: &mut Ui, percent: u8) {
    let p = pal(ui);
    // As tall as the line of text it replaces, so the panel doesn't change height.
    let line = ui.fonts_mut(|f| f.row_height(&FontId::proportional(11.0)));
    let (rect, _) = ui.allocate_exact_size(Vec2::new(180.0_f32.min(ui.available_width()), line), Sense::hover());
    let track = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), 4.0));
    ui.painter().rect_filled(track, 2.0, p.off);
    let filled = Rect::from_min_size(track.min, Vec2::new(track.width() * percent as f32 / 100.0, track.height()));
    ui.painter().rect_filled(filled, 2.0, p.ac);
}

/// The connection status in a pill: a colored dot and the status.
fn status_pill(ui: &mut Ui, status: Status) {
    let p = pal(ui);
    let dot = match status {
        Status::Connected => p.ok,
        Status::Away => p.ac,
        Status::NotConnected => p.tx3,
        Status::Paused => p.wa,
        Status::Attention => p.bad,
    };
    let font = FontId::proportional(12.0);
    let galley = ui.painter().layout_no_wrap(status.title().to_owned(), font, p.tx2);
    let size = Vec2::new(10.0 + 7.0 + 6.0 + galley.size().x + 10.0, 22.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect(rect, 11.0, p.raise, Stroke::new(1.0_f32, p.line), StrokeKind::Middle);
    painter.circle_filled(Pos2::new(rect.left() + 13.5, rect.center().y), 3.5, dot);
    painter.galley(Pos2::new(rect.left() + 23.0, rect.center().y - galley.size().y / 2.0), galley, p.tx2);
}

/// The number of PCs, in a small chip.
fn count_chip(ui: &mut Ui, count: usize) {
    let p = pal(ui);
    let galley = ui.painter().layout_no_wrap(count.to_string(), FontId::proportional(11.0), p.tx2);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(galley.size().x + 16.0, 18.0), Sense::hover());
    ui.painter().rect(rect, 9.0, p.raise, Stroke::new(1.0_f32, p.line), StrokeKind::Middle);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, p.tx2);
}

/// An icon followed by text, as one piece of text for a button.
fn icon_text(icon: &str, text: &str, size: f32, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let format = |font: FontId| TextFormat { font_id: font, color, valign: Align::Center, ..Default::default() };
    job.append(icon, 0.0, format(icon_font(size + 1.0)));
    job.append(text, 6.0, format(FontId::proportional(size)));
    job
}

/// A plain button with an icon before its text.
fn icon_button(ui: &mut Ui, icon: &str, text: &str, size: f32) -> Response {
    let p = pal(ui);
    let height = if size < 12.0 { 24.0 } else { CONTROL_HEIGHT };
    ui.scope(|ui| {
        if size < 12.0 {
            ui.spacing_mut().button_padding = egui::vec2(10.0, 3.0);
            ui.spacing_mut().interact_size.y = height;
        }
        ui.add(egui::Button::new(icon_text(icon, text, size, p.tx)).min_size(Vec2::new(0.0, height)))
    })
    .inner
}

/// The main action: solid accent with white text.
fn primary_button(ui: &mut Ui, text: &str, size: Vec2) -> Response {
    let p = pal(ui);
    ui.add(egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(p.ac).stroke(Stroke::NONE).min_size(size))
}

/// Text in the accent color that acts as a button.
fn link_button(ui: &mut Ui, text: &str) -> Response {
    let p = pal(ui);
    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(p.ac)).sense(Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A title, a quiet line under it, and a switch on the right. Returns true when toggled.
fn setting_row(ui: &mut Ui, title: &str, detail: &str, on: &mut bool) -> bool {
    let p = pal(ui);
    let mut changed = false;
    let w = ui.available_width();
    ui.allocate_ui_with_layout(Vec2::new(w, 36.0), Layout::left_to_right(Align::Center), |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(title).color(p.tx));
            ui.label(RichText::new(detail).size(12.0).color(p.tx2));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            changed = toggle(ui, on).changed();
        });
    });
    changed
}

/// Like `setting_row`, for the highlighted row: the quiet line is in the accent's text shade.
fn setting_row_tinted(ui: &mut Ui, title: &str, detail: &str, on: &mut bool) -> bool {
    let p = pal(ui);
    let mut changed = false;
    let w = ui.available_width();
    ui.allocate_ui_with_layout(Vec2::new(w, 36.0), Layout::left_to_right(Align::Center), |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(title).color(p.tx));
            ui.label(RichText::new(detail).size(12.0).color(p.act));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            changed = toggle(ui, on).changed();
        });
    });
    changed
}

fn toggle(ui: &mut Ui, on: &mut bool) -> Response {
    let p = pal(ui);
    let (rect, mut response) = ui.allocate_exact_size(Vec2::new(36.0, 20.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool(response.id, *on);
    let off = if response.hovered() { p.line2 } else { p.off };
    let track = if *on { p.ac } else { off };
    ui.painter().rect_filled(rect, 10.0, track);
    let x = egui::lerp((rect.left() + 10.0)..=(rect.right() - 10.0), t);
    ui.painter().circle_filled(Pos2::new(x, rect.center().y), 7.0, Color32::WHITE);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A slider in the accent color: filled up to the value, a white knob with a blue ring.
fn slider(ui: &mut Ui, value: &mut u32, (min, max): (u32, u32), step: u32, width: f32) -> Response {
    let p = pal(ui);
    let (rect, mut response) = ui.allocate_exact_size(Vec2::new(width.max(40.0), 20.0), Sense::click_and_drag());
    let track = Rect::from_center_size(rect.center(), Vec2::new(rect.width() - 16.0, 4.0));
    if let Some(pos) = response.interact_pointer_pos() {
        let t = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
        let raw = min as f32 + t * (max - min) as f32;
        let snapped = ((raw / step as f32).round() as u32 * step).clamp(min, max);
        if snapped != *value {
            *value = snapped;
            response.mark_changed();
        }
    }
    let t = (*value).saturating_sub(min) as f32 / (max - min) as f32;
    let x = track.left() + t * track.width();
    let painter = ui.painter();
    painter.rect_filled(track, 2.0, p.off);
    painter.rect_filled(Rect::from_min_max(track.min, Pos2::new(x, track.max.y)), 2.0, p.ac);
    painter.circle(Pos2::new(x, rect.center().y), 8.0, Color32::WHITE, Stroke::new(2.0_f32, p.ac));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A round arrow floating over the edge of the list of PCs: tinted with an accent ring,
/// filled in when the mouse is over it, with a tooltip.
fn floating_arrow(ui: &mut Ui, center: Pos2, icon: &str, id: &str, tip: &str) -> bool {
    let p = pal(ui);
    let rect = Rect::from_center_size(center, Vec2::splat(ARROW_SIZE));
    let response = ui
        .interact(rect, ui.scope_id().with(("arrow", id)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip);
    let (fill, ring, color) = if response.hovered() { (p.ac, p.ac, Color32::WHITE) } else { (p.acbg2, p.ac, p.ac) };
    ui.painter().circle(center, ARROW_SIZE / 2.0, fill, Stroke::new(1.0_f32, ring));
    ui.painter().text(center, Align2::CENTER_CENTER, icon, icon_font(18.0), color);
    response.clicked()
}

/// The list's edge fading into the card: from clear to `color`, towards the top or the
/// bottom edge. Solid for the last part, so the arrow has a calm background and bright
/// buttons in the cut-off row don't show through.
fn fade(ui: &Ui, rect: Rect, color: Color32, towards_top: bool) {
    let mut mesh = egui::Mesh::default();
    // Rows of vertices from the clear end to the solid edge.
    let stops = [(0.0, Color32::TRANSPARENT), (0.4, color.gamma_multiply(0.8)), (0.65, color), (1.0, color)];
    for (t, c) in stops {
        let y = if towards_top { rect.bottom() - t * rect.height() } else { rect.top() + t * rect.height() };
        mesh.colored_vertex(Pos2::new(rect.left(), y), c);
        mesh.colored_vertex(Pos2::new(rect.right(), y), c);
    }
    for i in 0..(stops.len() as u32 - 1) {
        let k = i * 2;
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 3, k + 2);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// What the Screen layout card's row doesn't show: "1 above · +1 left", or empty.
fn hidden_text(sides: &[Vec<PeerView>; 4]) -> String {
    let [lefts, rights, aboves, belows] = sides;
    let mut parts = Vec::new();
    for (list, side) in [(aboves, "above"), (belows, "below")] {
        if !list.is_empty() {
            parts.push(format!("{} {side}", list.len()));
        }
    }
    for (list, side) in [(lefts, "left"), (rights, "right")] {
        if list.len() > 1 {
            parts.push(format!("+{} {side}", list.len() - 1));
        }
    }
    parts.join(" · ")
}

/// "1st", "2nd", "3rd", "4th"...
fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (1, 11) | (2, 12) | (3, 13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// A small outlined pill with quiet text, on the right of a card's title row.
fn hint_pill(ui: &mut Ui, text: &str) {
    let p = pal(ui);
    Frame::NONE
        .stroke(Stroke::new(1.0_f32, p.line2))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 1))
        .show(ui, |ui| ui.label(RichText::new(text).size(11.0).color(p.tx2)));
}

/// An edge fading into the card, from clear to `color`, towards the left (0), right (1),
/// top (2) or bottom (3) of `rect`.
fn fade_towards(ui: &Ui, rect: Rect, color: Color32, towards: usize) {
    let mut mesh = egui::Mesh::default();
    let stops = [(0.0, Color32::TRANSPARENT), (0.45, color.gamma_multiply(0.85)), (0.7, color), (1.0, color)];
    for (t, c) in stops {
        let (a, b) = match towards {
            0 => {
                let x = rect.right() - t * rect.width();
                (Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom()))
            }
            1 => {
                let x = rect.left() + t * rect.width();
                (Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom()))
            }
            2 => {
                let y = rect.bottom() - t * rect.height();
                (Pos2::new(rect.left(), y), Pos2::new(rect.right(), y))
            }
            _ => {
                let y = rect.top() + t * rect.height();
                (Pos2::new(rect.left(), y), Pos2::new(rect.right(), y))
            }
        };
        mesh.colored_vertex(a, c);
        mesh.colored_vertex(b, c);
    }
    for i in 0..(stops.len() as u32 - 1) {
        let k = i * 2;
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 3, k + 2);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// One screen in the layout: this PC, a placed PC, or an empty spot. Brighter under the
/// mouse; this PC is outlined in blue.
fn screen_card(ui: &mut Ui, rect: Rect, card: &Card, id: &str) {
    let p = pal(ui);
    let hovered = ui.interact(rect, ui.scope_id().with(("screen", id)), Sense::hover()).hovered();
    let painter = ui.painter().clone();
    let c = rect.center();

    let Some(name) = &card.name else {
        dashed_rect(&painter, rect.shrink(1.0), if hovered { p.tx3 } else { p.line2 });
        painter.text(Pos2::new(c.x, c.y - 9.0), Align2::CENTER_CENTER, "+", FontId::proportional(18.0), p.tx3);
        painter.text(Pos2::new(c.x, c.y + 12.0), Align2::CENTER_CENTER, &card.sub, FontId::proportional(11.0), p.tx3);
        return;
    };

    let (fill, stroke) = if card.me {
        (p.acbg, Stroke::new(1.5_f32, if hovered { p.act } else { p.ac }))
    } else {
        (if hovered { p.hov } else { p.raise }, Stroke::new(1.0_f32, if hovered { p.tx3 } else { p.line2 }))
    };
    painter.rect(rect.shrink(0.5), 12.0, fill, stroke, StrokeKind::Middle);

    // The device in a small tile.
    let tile = Rect::from_center_size(Pos2::new(c.x, rect.top() + 24.0), Vec2::new(38.0, 30.0));
    let (tile_fill, glyph) = if card.me { (p.acbg2, p.act) } else { (p.card, p.tx) };
    painter.rect_filled(tile, 9.0, tile_fill);
    painter.text(tile.center(), Align2::CENTER_CENTER, if card.laptop { I_LAPTOP } else { I_DESKTOP }, icon_font(22.0), glyph);

    // Long names shrink a little, then get shortened, so they never spill over the card.
    let (label, size) = fit(ui, name, rect.width() - 14.0, 13.0, semibold);
    painter.text(Pos2::new(c.x, rect.top() + 52.0), Align2::CENTER_CENTER, label, semibold(size), p.tx);
    painter.text(
        Pos2::new(c.x, rect.top() + 69.0),
        Align2::CENTER_CENTER,
        &card.sub,
        FontId::proportional(11.0),
        if card.me { p.act } else { p.tx2 },
    );
    if !card.me {
        painter.circle_filled(Pos2::new(rect.right() - 10.0, rect.top() + 10.0), 3.5, if card.online { p.ok } else { p.tx3 });
    }
    if let Some(badge) = card.badge {
        draw_badge(&painter, Pos2::new(c.x, rect.top()), badge, p);
    }
}

/// "Server" on a blue pill, centered on a screen card's top edge.
fn draw_badge(painter: &egui::Painter, center: Pos2, badge: Badge, p: Pal) {
    let text = match badge {
        Badge::Server => "Server",
        Badge::InUse => "Server · in use",
    };
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(11.0), Color32::WHITE);
    let (icon_w, pad, gap, h) = (12.0, 10.0, 4.0, 19.0);
    let w = pad + icon_w + gap + galley.size().x + pad;
    let pill = Rect::from_center_size(center, Vec2::new(w, h));
    painter.rect_filled(pill, h / 2.0, p.ac);
    painter.text(Pos2::new(pill.left() + pad + icon_w / 2.0, pill.center().y), Align2::CENTER_CENTER, I_KEYBOARD, icon_font(12.0), Color32::WHITE);
    painter.galley(Pos2::new(pill.left() + pad + icon_w + gap, pill.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
}

fn dashed_rect(p: &egui::Painter, r: Rect, color: Color32) {
    let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    for pair in corners.windows(2) {
        p.extend(egui::Shape::dashed_line(pair, Stroke::new(1.0_f32, color), 5.0, 4.0));
    }
}

/// A trash can that shows when the row is under the mouse; red when pointed at.
fn trash_button(ui: &mut Ui, row_hovered: bool) -> bool {
    let p = pal(ui);
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(CONTROL_HEIGHT), Sense::click());
    if !row_hovered && !response.hovered() {
        return false;
    }
    let response = response.on_hover_text("Forget this PC").on_hover_cursor(egui::CursorIcon::PointingHand);
    let color = if response.hovered() {
        ui.painter().rect(rect, 8.0, p.bad.gamma_multiply(0.15), Stroke::new(1.0_f32, p.bad.gamma_multiply(0.7)), StrokeKind::Middle);
        p.bad
    } else {
        p.tx2
    };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, I_TRASH, icon_font(16.0), color);
    response.clicked()
}

/// The version and this PC's ID on the left, and the GitHub badge on the right.
fn footer(ui: &mut Ui, my_id: &str) {
    let p = pal(ui);
    let w = ui.available_width();
    ui.allocate_ui_with_layout(Vec2::new(w, 40.0), Layout::left_to_right(Align::Center), |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                RichText::new(format!("HomeKVM {} · encrypted, paired PCs only", env!("CARGO_PKG_VERSION"))).size(12.0).color(p.tx3),
            );
            let mut job = LayoutJob::default();
            job.append("This PC's ID: ", 0.0, TextFormat { font_id: FontId::proportional(12.0), color: p.tx3, ..Default::default() });
            job.append(my_id, 0.0, TextFormat { font_id: FontId::monospace(11.5), color: p.tx2, ..Default::default() });
            ui.label(job);
        });
        ui.with_layout(Layout::right_to_left(Align::Center), about_badge);
    });
}

const REPO_URL: &str = "https://github.com/saugatadatta/HomeKVM";

/// The GitHub mark, "by Saugata Datta" over "View on GitHub ↗"; opens the repo.
fn about_badge(ui: &mut Ui) {
    let p = pal(ui);
    let font = FontId::proportional(11.5);
    let top = ui.painter().layout_no_wrap("by Saugata Datta".to_owned(), font.clone(), p.tx2);
    let bottom = ui.painter().layout_no_wrap("View on GitHub ↗".to_owned(), font, p.ac);
    let (pad, icon, gap) = (12.0, 18.0, 8.0);
    let width = pad + icon + gap + top.size().x.max(bottom.size().x) + pad;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 40.0), Sense::click());
    let response = response.on_hover_text(REPO_URL).on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(REPO_URL));
    }
    let hovered = response.hovered();
    let painter = ui.painter();
    painter.rect(rect, 10.0, p.card, Stroke::new(1.0_f32, if hovered { p.ac } else { p.line2 }), StrokeKind::Middle);
    painter.text(Pos2::new(rect.left() + pad + icon / 2.0, rect.center().y), Align2::CENTER_CENTER, I_GITHUB, icon_font(18.0), p.tx);
    let x = rect.left() + pad + icon + gap;
    let line_h = top.size().y;
    painter.galley(Pos2::new(x, rect.center().y - line_h), top, p.tx2);
    painter.galley(Pos2::new(x, rect.center().y), bottom, p.ac);
}

fn describe(a: &Attached) -> String {
    fn list(one: &str, many: &str, links: &[Link]) -> Option<String> {
        if links.is_empty() {
            return None;
        }
        let mut names: Vec<&str> = links.iter().map(|l| l.label()).collect();
        names.dedup();
        let count = if links.len() > 1 { format!("{} external {many}", links.len()) } else { format!("External {one}") };
        Some(format!("{count} ({})", names.join(", ")))
    }
    let mut parts: Vec<String> = [list("keyboard", "keyboards", &a.keyboards), list("mouse", "mice", &a.mice)]
        .into_iter()
        .flatten()
        .collect();
    if parts.is_empty() {
        parts.push("No external keyboard or mouse found".into());
    }
    if a.builtin_keyboard || a.builtin_pointer {
        parts.push("built-in keyboard or touchpad".into());
    }
    parts.join(" · ")
}

/// The largest size (from `max` down to 11) at which `s` fits in `max_width`. If it
/// doesn't fit even at 11, it is shortened with "…".
fn fit(ui: &Ui, s: &str, max_width: f32, max: f32, font: fn(f32) -> FontId) -> (String, f32) {
    let width = |t: &str, size: f32| ui.fonts_mut(|f| f.layout_no_wrap(t.to_owned(), font(size), Color32::WHITE).size().x);
    let mut size = max;
    while size >= 11.0 {
        if width(s, size) <= max_width {
            return (s.to_owned(), size);
        }
        size -= 0.5;
    }
    // The longest start of `s` that fits with "…": found by halving, so even a very
    // long text takes only a few measurements.
    let chars: Vec<char> = s.chars().take(256).collect();
    let cut = |n: usize| format!("{}…", chars[..n].iter().collect::<String>().trim_end());
    let (mut lo, mut hi) = (1usize, chars.len().saturating_sub(1).max(1));
    if width(&cut(lo), 11.0) > max_width {
        return (cut(lo), 11.0);
    }
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if width(&cut(mid), 11.0) <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    (cut(lo), 11.0)
}

// ---- Diagnostics --------------------------------------------------------------------------

/// The Diagnostics lines: health, label and what happened.
fn diagnostics(view: &NetView) -> Vec<(Health, &'static str, String)> {
    if store_demo() {
        return demo::diagnostics();
    }
    let (hooks_h, hooks) = crate::input::diag::hooks_row();
    let (mut keys_h, mut keys) = crate::input::diag::keys_row();
    // The PC this one controlled typed some keys into an administrator window, where
    // Windows dropped them (unless keys are blocked here, which says more).
    if let (Some((name, n)), false) = (&view.admin_window, keys_h == Health::Failed) {
        keys_h = Health::Waiting;
        let (count, verb) = if *n == 1 { ("1 key".to_string(), "was") } else { (format!("{n} keys"), "were") };
        keys = format!("{name}: {count} went to a window HomeKVM can't type in and {verb}n't typed");
    }
    let (sent_h, sent) = activity::copy_sent_row();
    let (got_h, got) = activity::copy_got_row();
    let (files_h, files) = activity::files_row();
    let (link_h, link) = link_row(view);
    vec![
        (hooks_h, "Hooks", hooks),
        (keys_h, "Keys", keys),
        (sent_h, "Copy sent", sent),
        (got_h, "Copy got", got),
        (files_h, "Files", files),
        (link_h, "Link", link),
    ]
}

/// Which paired PCs are connected right now.
fn link_row(view: &NetView) -> (Health, String) {
    let paired: Vec<&PeerView> = view.peers.iter().filter(|p| p.paired).collect();
    let connected: Vec<String> = paired
        .iter()
        .filter(|p| p.connected)
        .map(|p| match &p.addr {
            Some(a) => format!("{} · {a}", p.name),
            None => p.name.clone(),
        })
        .collect();
    if paired.is_empty() {
        (Health::Idle, "no paired PC yet".into())
    } else if !connected.is_empty() {
        (Health::Ok, format!("{} · encrypted", connected.join(", ")))
    } else if paired.iter().any(|p| p.found) {
        (Health::Waiting, "reconnecting…".into())
    } else {
        (Health::Waiting, format!("{} paired · offline", paired.len()))
    }
}

/// Plain text for "Copy report".
fn report(rows: &[(Health, &'static str, String)]) -> String {
    let mut out = format!("HomeKVM {} diagnostics\n", env!("CARGO_PKG_VERSION"));
    for (health, label, value) in rows {
        out.push_str(&format!("{label}: {} · {value}\n", health.word()));
    }
    out
}

/// One Diagnostics line: a colored dot, the label, and the value (shortened to fit; the
/// whole value shows when pointed at).
fn diag_row(ui: &mut Ui, health: Health, label: &str, value: &str) {
    let p = pal(ui);
    let w = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(w, 17.0), Sense::hover());
    let dot = match health {
        Health::Ok => p.ok,
        Health::Waiting => p.wa,
        Health::Failed => p.bad,
        Health::Idle => p.tx3,
    };
    let label_w = 74.0;
    let x = rect.left() + 14.0 + label_w;
    let (shown, size) = fit(ui, value, rect.right() - x, 12.0, FontId::proportional);
    let painter = ui.painter();
    let y = rect.center().y;
    painter.circle_filled(Pos2::new(rect.left() + 3.5, y), 3.5, dot);
    painter.text(Pos2::new(rect.left() + 14.0, y), Align2::LEFT_CENTER, label, FontId::proportional(12.0), p.tx2);
    let color = if health == Health::Failed { p.bad } else { p.tx };
    painter.text(Pos2::new(x, y), Align2::LEFT_CENTER, &shown, FontId::proportional(size), color);
    if shown != value {
        response.on_hover_text(value);
    }
}

/// Dev check of the window's look, for UI library updates: draws the window with the
/// sample data into a picture with a small software renderer, so the look before and
/// after an update can be compared without running HomeKVM (no window, network or
/// hooks). Writes a PPM picture:
///
///     HOMEKVM_DEMO=store HOMEKVM_THEME=dark HOMEKVM_SNAPSHOT=dark.ppm cargo test window_picture -- --ignored
///
/// HOMEKVM_DEMO=store-pair adds the pairing request, store-many more PCs than fit;
/// HOMEKVM_THEME is dark or light. HOMEKVM_SCROLL=n starts the list n rows down, and
/// HOMEKVM_HOVER=x,y puts the mouse there (in points), long enough for tooltips.
#[cfg(test)]
mod snapshot {
    use super::*;
    use egui::epaint::{ClippedPrimitive, ImageData, Primitive, TextureId};
    use std::collections::HashMap;

    /// Display scaling for the picture (150%).
    const SCALE: f32 = 1.5;

    struct Texture {
        size: [usize; 2],
        pixels: Vec<Color32>,
    }

    fn image_pixels(image: &ImageData) -> (Vec<Color32>, [usize; 2]) {
        match image {
            ImageData::Color(c) => (c.pixels().to_vec(), c.resolution()),
            }
    }

    fn apply(textures: &mut HashMap<TextureId, Texture>, delta: &mut egui::TexturesDelta) {
        for (id, d) in delta.set.iter().flat_map(|(id, ds)| ds.iter().map(move |d| (id, d))) {
            let (pixels, size) = image_pixels(&d.image);
            match d.pos {
                None => {
                    textures.insert(*id, Texture { size, pixels });
                }
                Some([x0, y0]) => {
                    let t = textures.get_mut(id).expect("partial update of a known texture");
                    for y in 0..size[1] {
                        for x in 0..size[0] {
                            t.pixels[(y0 + y) * t.size[0] + x0 + x] = pixels[y * size[0] + x];
                        }
                    }
                }
            }
        }
        for id in &delta.free {
            textures.remove(id);
        }
        delta.clear();
    }

    #[test]
    #[ignore]
    fn window_picture() {
        let out = std::env::var("HOMEKVM_SNAPSHOT").expect("set HOMEKVM_SNAPSHOT=picture.ppm");
        assert!(store_demo(), "set HOMEKVM_DEMO=store or store-pair");
        let ctx = Context::default();
        ctx.set_pixels_per_point(SCALE);
        let (net, tray) = (NetHandle::dummy(), TrayHandle::dummy());
        let mut app = App::new(&ctx, Config::default(), Arc::new(Shared::default()), tray, net);
        let mut textures = HashMap::new();
        let mut height = 640.0;
        let mut shapes = Vec::new();
        app.first_peer = std::env::var("HOMEKVM_SCROLL").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
        let hover = std::env::var("HOMEKVM_HOVER").ok().and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some(Pos2::new(x.trim().parse().ok()?, y.trim().parse().ok()?))
        });
        // A few frames: egui measures on the first ones, and the columns even out.
        for frame in 0..10 {
            app.view = demo::view();
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(crate::WINDOW_WIDTH, height))),
                time: Some(frame as f64 * 0.2),
                // Moved there once; tooltips show once the mouse stays still.
                events: hover.filter(|_| frame == 0).map(|at| vec![egui::Event::PointerMoved(at)]).unwrap_or_default(),
                ..Default::default()
            };
            let mut needed = height;
            let mut output = ctx.run_ui(input, |ui| needed = app.panel(ui));
            apply(&mut textures, &mut output.textures_delta);
            shapes = output.shapes;
            height = needed;
        }
        let primitives = ctx.tessellate(shapes, SCALE);
        let (w, h) = ((crate::WINDOW_WIDTH * SCALE).round() as usize, (height * SCALE).round() as usize);
        let mut img = vec![[0.0f32; 4]; w * h];
        for p in &primitives {
            draw(&mut img, w, h, p, &textures);
        }
        let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
        for px in &img {
            for c in &px[..3] {
                ppm.push((c.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
        std::fs::write(&out, ppm).expect("write the picture");
    }

    fn rgba(c: Color32) -> [f32; 4] {
        let [r, g, b, a] = c.to_array();
        [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a as f32 / 255.0]
    }

    /// Bilinear, like the GPU (premultiplied colors).
    fn sample(t: &Texture, u: f32, v: f32) -> [f32; 4] {
        let (x, y) = (u * t.size[0] as f32 - 0.5, v * t.size[1] as f32 - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let at = |xi: f32, yi: f32| {
            let xi = (xi as isize).clamp(0, t.size[0] as isize - 1) as usize;
            let yi = (yi as isize).clamp(0, t.size[1] as isize - 1) as usize;
            rgba(t.pixels[yi * t.size[0] + xi])
        };
        let (a, b, c, d) = (at(x0, y0), at(x0 + 1.0, y0), at(x0, y0 + 1.0), at(x0 + 1.0, y0 + 1.0));
        let mut o = [0.0; 4];
        for i in 0..4 {
            o[i] = (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy;
        }
        o
    }

    fn edge(a: (f32, f32), b: (f32, f32), p: (f32, f32)) -> f32 {
        (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
    }

    /// Which of two triangles sharing an edge owns the pixels exactly on it, so they're
    /// drawn once (the triangles go round it in opposite directions).
    fn owns(a: (f32, f32), b: (f32, f32)) -> bool {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        dy > 0.0 || (dy == 0.0 && dx > 0.0)
    }

    fn draw(img: &mut [[f32; 4]], w: usize, h: usize, p: &ClippedPrimitive, textures: &HashMap<TextureId, Texture>) {
        let Primitive::Mesh(mesh) = &p.primitive else { return };
        let Some(tex) = textures.get(&mesh.texture_id) else { return };
        let c = p.clip_rect;
        let clip_x = ((c.min.x * SCALE).round().max(0.0) as usize, ((c.max.x * SCALE).round().max(0.0) as usize).min(w));
        let clip_y = ((c.min.y * SCALE).round().max(0.0) as usize, ((c.max.y * SCALE).round().max(0.0) as usize).min(h));
        for tri in mesh.indices.as_chunks::<3>().0 {
            let mut v = [&mesh.vertices[tri[0] as usize], &mesh.vertices[tri[1] as usize], &mesh.vertices[tri[2] as usize]];
            let pos = |v: &egui::epaint::Vertex| (v.pos.x * SCALE, v.pos.y * SCALE);
            let mut area = edge(pos(v[0]), pos(v[1]), pos(v[2]));
            if area == 0.0 {
                continue;
            }
            if area < 0.0 {
                v.swap(1, 2);
                area = -area;
            }
            let q = [pos(v[0]), pos(v[1]), pos(v[2])];
            let min_x = q.iter().map(|p| p.0).fold(f32::MAX, f32::min).floor().max(clip_x.0 as f32) as usize;
            let max_x = (q.iter().map(|p| p.0).fold(f32::MIN, f32::max).ceil() as usize).min(clip_x.1);
            let min_y = q.iter().map(|p| p.1).fold(f32::MAX, f32::min).floor().max(clip_y.0 as f32) as usize;
            let max_y = (q.iter().map(|p| p.1).fold(f32::MIN, f32::max).ceil() as usize).min(clip_y.1);
            let colors = [rgba(v[0].color), rgba(v[1].color), rgba(v[2].color)];
            let edges = [(1, 2), (2, 0), (0, 1)];
            for y in min_y..max_y {
                for x in min_x..max_x {
                    let pt = (x as f32 + 0.5, y as f32 + 0.5);
                    let mut wts = [0.0f32; 3];
                    let mut inside = true;
                    for (i, &(a, b)) in edges.iter().enumerate() {
                        let e = edge(q[a], q[b], pt);
                        if e < 0.0 || (e == 0.0 && !owns(q[a], q[b])) {
                            inside = false;
                            break;
                        }
                        wts[i] = e / area;
                    }
                    if !inside {
                        continue;
                    }
                    let u = wts[0] * v[0].uv.x + wts[1] * v[1].uv.x + wts[2] * v[2].uv.x;
                    let t = wts[0] * v[0].uv.y + wts[1] * v[1].uv.y + wts[2] * v[2].uv.y;
                    let texel = sample(tex, u, t);
                    let dst = &mut img[y * w + x];
                    let src_a = (wts[0] * colors[0][3] + wts[1] * colors[1][3] + wts[2] * colors[2][3]) * texel[3];
                    for i in 0..4 {
                        let s = (wts[0] * colors[0][i] + wts[1] * colors[1][i] + wts[2] * colors[2][i]) * texel[i];
                        dst[i] = s + dst[i] * (1.0 - src_a);
                    }
                }
            }
        }
    }
}
