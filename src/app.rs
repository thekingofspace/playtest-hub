//! The window: a list of games with their buttons, and the background work behind them.

use eframe::egui::{
    self, Align, Align2, Button, Color32, CornerRadius, FontId, Frame, Layout, Margin, ProgressBar,
    RichText, ScrollArea, Sense, Stroke, TextureHandle, TextureOptions, Ui, Vec2, vec2,
};
use std::collections::{BTreeMap, VecDeque};
use std::process::Child;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use crate::config::APP_NAME;
use crate::index::{Entry, GameIndex, MainIndex};
use crate::install::{self, Step};
use crate::net::{Freshness, Net};
use crate::store::{Installed, Store};

const BACKGROUND: Color32 = Color32::from_rgb(0x17, 0x19, 0x1d);
const CARD: Color32 = Color32::from_rgb(0x21, 0x24, 0x2a);
const LINE: Color32 = Color32::from_rgb(0x33, 0x37, 0x3f);
const TEXT: Color32 = Color32::from_rgb(0xec, 0xea, 0xe4);
const DIM: Color32 = Color32::from_rgb(0xa3, 0xa7, 0xb0);
const ACCENT: Color32 = Color32::from_rgb(0xf5, 0xb9, 0x41);
const ON_ACCENT: Color32 = Color32::from_rgb(0x24, 0x1a, 0x05);
const BAD: Color32 = Color32::from_rgb(0xff, 0x8f, 0x80);

const ICON_SIZE: f32 = 64.0;
/// How many games are looked up at the same time.
const LOOKUPS: usize = 6;

/// Something a background thread reports.
enum Event {
    List {
        result: Result<MainIndex, String>,
        freshness: Freshness,
    },
    Game {
        id: String,
        result: Result<GameIndex, String>,
    },
    Icon {
        id: String,
        image: egui::ColorImage,
    },
    Progress {
        id: String,
        step: Step,
    },
    Installed {
        id: String,
        result: Result<Outcome, String>,
    },
    Removed {
        id: String,
        result: Result<(), String>,
    },
}

enum Outcome {
    New(Installed),
    AlreadyCurrent,
}

/// What a game is busy with.
#[derive(PartialEq)]
enum Job {
    Checking,
    Installing(Step),
    Removing,
}

/// A line under a game's description about the last thing that happened.
enum Note {
    Info(String),
    Error(String),
}

#[derive(Default)]
struct Row {
    /// Missing for an installed game that is no longer in the main index.
    entry: Option<Entry>,
    current: Option<GameIndex>,
    job: Option<Job>,
    note: Option<Note>,
    icon: Option<TextureHandle>,
    process: Option<Child>,
}

#[derive(Clone, Copy)]
enum Action {
    Play,
    /// Installs, or looks for an update and installs it.
    Refresh,
    /// Reads the game's index again after that failed.
    LookUp,
    AskUninstall,
}

/// Starts work on other threads and brings back what they report.
#[derive(Clone)]
struct Background {
    net: Arc<Net>,
    events: Sender<Event>,
    ctx: egui::Context,
}

pub struct HubApp {
    store: Store,
    background: Background,
    events: Receiver<Event>,
    /// Games in the order of the main index, then installed ones it no longer lists.
    order: Vec<String>,
    rows: BTreeMap<String, Row>,
    loading: bool,
    list_error: Option<String>,
    problems: Vec<String>,
    uninstalling: Option<String>,
}

impl HubApp {
    pub fn new(ctx: &egui::Context, store: Store, net: Net) -> Self {
        apply_style(ctx);
        let (sender, events) = channel();
        let mut app = Self {
            background: Background {
                net: Arc::new(net),
                events: sender,
                ctx: ctx.clone(),
            },
            events,
            order: Vec::new(),
            rows: BTreeMap::new(),
            loading: false,
            list_error: None,
            problems: Vec::new(),
            uninstalling: None,
            store,
        };
        app.arrange(Vec::new());
        app.load_list(Freshness::Cached);
        app
    }

    /// Whether anything is still running in the background.
    pub fn is_busy(&self) -> bool {
        self.loading || self.rows.values().any(|row| row.job.is_some())
    }

    fn load_list(&mut self, freshness: Freshness) {
        self.loading = true;
        self.background.run(move |background| {
            let result = background
                .net
                .main_index(freshness)
                .map_err(|error| format!("{error:#}"));
            background.send(Event::List { result, freshness });
        });
    }

    /// Reads the index of each game, without installing anything.
    fn look_up(&mut self, games: Vec<Entry>, freshness: Freshness) {
        for entry in &games {
            let row = self.row(&entry.id);
            row.job = Some(Job::Checking);
            row.note = None;
        }
        self.background.look_up(games, freshness);
    }

    /// Rebuilds the order of the rows, keeping what is known about each game.
    fn arrange(&mut self, entries: Vec<Entry>) {
        self.order = entries.iter().map(|entry| entry.id.clone()).collect();
        for row in self.rows.values_mut() {
            row.entry = None;
        }
        for entry in entries {
            let row = self.rows.entry(entry.id.clone()).or_default();
            row.entry = Some(entry);
        }
        for id in self.store.state.games.keys() {
            if !self.order.contains(id) {
                self.order.push(id.clone());
            }
            let row = self.rows.entry(id.clone()).or_default();
            if row.icon.is_none()
                && let Ok(bytes) = std::fs::read(self.store.folders.icon(id))
                && let Some(image) = to_color_image(&bytes)
            {
                row.icon = Some(load_texture(&self.background.ctx, id, image));
            }
        }
        self.rows.retain(|id, _| self.order.contains(id));
    }

    fn handle_events(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::List {
                    result: Ok(list),
                    freshness,
                } => {
                    self.loading = false;
                    self.list_error = None;
                    self.problems = list.problems;
                    self.arrange(list.games.clone());
                    // A game being installed reads its own index.
                    let idle = |entry: &Entry| self.rows[&entry.id].job.is_none();
                    let games: Vec<_> = list.games.into_iter().filter(idle).collect();
                    self.look_up(games, freshness);
                }
                Event::List {
                    result: Err(error), ..
                } => {
                    self.loading = false;
                    self.list_error = Some(error);
                }
                Event::Game { id, result } => {
                    let row = self.row(&id);
                    match result {
                        Ok(game) => {
                            row.current = Some(game);
                        }
                        Err(error) => row.note = Some(Note::Error(error)),
                    }
                    if row.job == Some(Job::Checking) {
                        row.job = None;
                    }
                }
                Event::Icon { id, image } => {
                    let texture = load_texture(&self.background.ctx, &id, image);
                    self.row(&id).icon = Some(texture);
                }
                Event::Progress { id, step } => self.row(&id).job = Some(Job::Installing(step)),
                Event::Installed { id, result } => {
                    let updating = self.store.state.games.contains_key(&id);
                    let note = match result {
                        Ok(Outcome::New(installed)) => {
                            let verb = if updating { "Updated to" } else { "Installed" };
                            let note = format!("{verb} {}", installed.version);
                            self.store.state.games.insert(id.clone(), installed);
                            self.save_or(Note::Info(note))
                        }
                        Ok(Outcome::AlreadyCurrent) => {
                            Note::Info("You have the latest version".into())
                        }
                        Err(error) => Note::Error(error),
                    };
                    let row = self.row(&id);
                    row.job = None;
                    row.note = Some(note);
                }
                Event::Removed { id, result } => {
                    let note = match result {
                        Ok(()) => {
                            self.store.state.games.remove(&id);
                            self.save_or(Note::Info("Uninstalled".into()))
                        }
                        Err(error) => Note::Error(error),
                    };
                    let row = self.row(&id);
                    row.job = None;
                    row.note = Some(note);
                    if row.entry.is_none() && !self.store.state.games.contains_key(&id) {
                        self.order.retain(|other| *other != id);
                        self.rows.remove(&id);
                    }
                }
            }
        }
    }

    fn row(&mut self, id: &str) -> &mut Row {
        self.rows.entry(id.to_owned()).or_default()
    }

    /// Saves the state; the note becomes the error if that fails.
    fn save_or(&self, note: Note) -> Note {
        match self.store.save() {
            Ok(()) => note,
            Err(error) => Note::Error(format!("{error:#}")),
        }
    }

    fn act(&mut self, id: &str, action: Action) {
        let installed = self.store.state.games.get(id).cloned();
        match action {
            Action::Play => {
                let Some(installed) = installed else { return };
                let result = install::launch(&self.store.folders, id, &installed);
                let row = self.row(id);
                match result {
                    Ok(process) => {
                        row.process = Some(process);
                        row.note = None;
                    }
                    Err(error) => row.note = Some(Note::Error(format!("{error:#}"))),
                }
            }
            Action::Refresh => {
                let row = self.row(id);
                let Some(entry) = row.entry.clone() else {
                    return;
                };
                row.job = Some(Job::Checking);
                row.note = None;
                let folders = self.store.folders.clone();
                let on_desktop = self.store.state.desktop_icons;
                self.background.run(move |background| {
                    let result =
                        background.refresh(&folders, &entry, installed.as_ref(), on_desktop);
                    let result = result.map_err(|error| format!("{error:#}"));
                    background.send(Event::Installed {
                        id: entry.id,
                        result,
                    });
                });
            }
            Action::LookUp => {
                if let Some(entry) = self.row(id).entry.clone() {
                    self.look_up(vec![entry], Freshness::Latest);
                }
            }
            Action::AskUninstall => self.uninstalling = Some(id.to_owned()),
        }
    }

    fn uninstall(&mut self, id: String) {
        let Some(installed) = self.store.state.games.get(&id).cloned() else {
            return;
        };
        self.row(&id).job = Some(Job::Removing);
        let folders = self.store.folders.clone();
        self.background.run(move |background| {
            let result = install::uninstall(&folders, &id, &installed);
            let result = result.map_err(|error| format!("{error:#}"));
            background.send(Event::Removed { id, result });
        });
    }

    pub fn show(&mut self, ui: &mut Ui) {
        self.handle_events();
        for row in self.rows.values_mut() {
            if let Some(process) = &mut row.process {
                if !matches!(process.try_wait(), Ok(None)) {
                    row.process = None;
                } else {
                    // Nothing else tells us when the game closes.
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_secs(1));
                }
            }
        }

        let margin = Margin::symmetric(24, 18);
        egui::Panel::top("header")
            .frame(Frame::new().fill(BACKGROUND).inner_margin(margin))
            .show_separator_line(false)
            .show(ui, |ui| self.show_header(ui));
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BACKGROUND)
                    .inner_margin(Margin { top: 0, ..margin }),
            )
            .show(ui, |ui| self.show_list(ui));
        self.show_uninstall_question(ui.ctx());
    }

    fn show_header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(APP_NAME).size(26.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if self.loading {
                    "Checking..."
                } else {
                    "Check all"
                };
                let check = ui
                    .add_enabled(!self.is_busy(), secondary(label))
                    .on_hover_text("Look for new games and updates. Nothing is installed yet.");
                if check.clicked() {
                    self.load_list(Freshness::Latest);
                }
                ui.add_space(8.0);
                let desktop = ui
                    .checkbox(
                        &mut self.store.state.desktop_icons,
                        "Add games to my desktop",
                    )
                    .on_hover_text("Applies the next time a game is installed or updated.");
                if desktop.changed()
                    && let Err(error) = self.store.save()
                {
                    self.list_error = Some(format!("{error:#}"));
                }
            });
        });
    }

    fn show_list(&mut self, ui: &mut Ui) {
        if let Some(error) = &self.list_error {
            ui.colored_label(BAD, error);
            ui.add_space(10.0);
        }
        for problem in &self.problems {
            ui.colored_label(BAD, format!("Skipped in the list: {problem}"));
        }
        if self.order.is_empty() {
            let text = if self.loading {
                "Getting the list of games..."
            } else if self.list_error.is_some() {
                "Games will show up here once the list loads."
            } else {
                "No games are listed yet."
            };
            ui.centered_and_justified(|ui| ui.label(RichText::new(text).size(16.0).color(DIM)));
            return;
        }
        let mut clicked = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for id in &self.order {
                let installed = self.store.state.games.get(id);
                if let Some(action) = show_row(ui, id, &self.rows[id], installed) {
                    clicked = Some((id.clone(), action));
                }
                ui.add_space(10.0);
            }
        });
        if let Some((id, action)) = clicked {
            self.act(&id, action);
        }
    }

    fn show_uninstall_question(&mut self, ctx: &egui::Context) {
        let Some(id) = self.uninstalling.clone() else {
            return;
        };
        let Some(installed) = self.store.state.games.get(&id) else {
            self.uninstalling = None;
            return;
        };
        let modal = egui::Modal::new(egui::Id::unique("uninstall"))
            .frame(Frame::popup(&ctx.global_style()).inner_margin(20))
            .show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(
                    RichText::new(format!("Uninstall {}?", installed.name))
                        .size(18.0)
                        .strong(),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "This deletes the game's folder, including any saves kept inside it.",
                    )
                    .color(DIM),
                );
                ui.add_space(14.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let uninstall = ui.add(primary("Uninstall")).clicked();
                    let cancel = ui.add(secondary("Cancel")).clicked();
                    (uninstall, cancel)
                })
                .inner
            });
        let (uninstall, cancel) = modal.inner;
        if uninstall {
            self.uninstall(id);
        }
        if uninstall || cancel || modal.should_close() {
            self.uninstalling = None;
        }
    }
}

impl eframe::App for HubApp {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.show(ui);
    }
}

impl Background {
    fn run(&self, work: impl FnOnce(&Self) + Send + 'static) {
        let background = self.clone();
        std::thread::spawn(move || work(&background));
    }

    fn send(&self, event: Event) {
        // Fails only when the window is gone.
        let _ = self.events.send(event);
        self.ctx.request_repaint();
    }

    /// Reads the index and icon of every game, a few at a time.
    fn look_up(&self, games: Vec<Entry>, freshness: Freshness) {
        let workers = games.len().min(LOOKUPS);
        let queue = Arc::new(Mutex::new(VecDeque::from(games)));
        for _ in 0..workers {
            let queue = queue.clone();
            self.run(move |background| {
                loop {
                    let next = queue.lock().expect("no worker panics").pop_front();
                    let Some(entry) = next else { break };
                    let result = background.net.game_index(&entry, freshness);
                    let icon = result.as_ref().ok().and_then(|game| game.icon.clone());
                    let result = result.map_err(|error| format!("{error:#}"));
                    background.send(Event::Game {
                        id: entry.id.clone(),
                        result,
                    });
                    if let Some(image) = icon
                        .and_then(|path| background.net.icon(&entry, &path).ok())
                        .and_then(|bytes| to_color_image(&bytes))
                    {
                        background.send(Event::Icon {
                            id: entry.id,
                            image,
                        });
                    }
                }
            });
        }
    }

    /// Reads the game's index again and installs its version unless that is the one here.
    fn refresh(
        &self,
        folders: &crate::store::Folders,
        entry: &Entry,
        installed: Option<&Installed>,
        on_desktop: bool,
    ) -> anyhow::Result<Outcome> {
        let game = self.net.game_index(entry, Freshness::Latest)?;
        self.send(Event::Game {
            id: entry.id.clone(),
            result: Ok(game.clone()),
        });
        let missing = |old: &Installed| !folders.game(&entry.id).join(&old.exe).is_file();
        if installed.is_some_and(|old| old.version == game.version && !missing(old)) {
            return Ok(Outcome::AlreadyCurrent);
        }
        let report = |step| {
            self.send(Event::Progress {
                id: entry.id.clone(),
                step,
            })
        };
        report(Step::Downloading {
            done: 0,
            total: None,
        });
        install::install(
            &self.net, folders, entry, &game, installed, on_desktop, &report,
        )
        .map(Outcome::New)
    }
}

fn show_row(ui: &mut Ui, id: &str, row: &Row, installed: Option<&Installed>) -> Option<Action> {
    let mut action = None;
    let current = row.current.as_ref();
    let name = current
        .map(|game| game.name.as_str())
        .or(installed.map(|game| game.name.as_str()))
        .or(row.entry.as_ref().and_then(|entry| entry.name.as_deref()))
        .unwrap_or(id);
    let description = current
        .map(|game| game.description.as_str())
        .or(installed.map(|game| game.description.as_str()))
        .or(row
            .entry
            .as_ref()
            .and_then(|entry| entry.description.as_deref()))
        .unwrap_or_default();

    let card = Frame::new().fill(CARD).corner_radius(10).inner_margin(14);
    card.show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.set_min_height(ICON_SIZE);
            show_icon(ui, name, row.icon.as_ref());
            ui.add_space(8.0);
            // The buttons are placed first, so long text wraps next to them.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                action = show_buttons(ui, row, installed);
                ui.add_space(8.0);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(name).size(18.0).strong());
                        ui.label(RichText::new(version_text(row, installed)).color(DIM));
                    });
                    if !description.is_empty() {
                        ui.label(RichText::new(description).color(DIM));
                    }
                    if let Some(notes) = current.and_then(|game| game.notes.as_deref()) {
                        ui.label(format!("To test: {notes}"));
                    }
                    show_status(ui, row, installed);
                });
            });
        });
    });
    action
}

fn show_icon(ui: &mut Ui, name: &str, icon: Option<&TextureHandle>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(ICON_SIZE), Sense::hover());
    if let Some(icon) = icon {
        let size = icon.resolution_vec2();
        let size = size * (ICON_SIZE / size.max_elem());
        let rect = Align2::CENTER_CENTER.align_size_within_rect(size, rect);
        egui::Image::new((icon.id(), size))
            .corner_radius(8)
            .paint_at(ui, rect);
    } else {
        ui.painter().rect_filled(rect, 8, LINE);
        let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        let font = FontId::proportional(30.0);
        ui.painter()
            .text(rect.center(), Align2::CENTER_CENTER, letter, font, DIM);
    }
}

/// Laid out from the right.
fn show_buttons(ui: &mut Ui, row: &Row, installed: Option<&Installed>) -> Option<Action> {
    let mut action = None;
    let running = row.process.is_some();
    let idle = row.job.is_none() && !running;
    let mut button = |ui: &mut Ui, enabled: bool, button: Button<'static>, hint: &str, does| {
        let mut response = ui.add_enabled(enabled, button);
        if !hint.is_empty() {
            response = response.on_hover_text(hint);
        }
        if response
            .on_disabled_hover_text(if running { "Close the game first" } else { "" })
            .clicked()
        {
            action = Some(does);
        }
    };
    let Some(installed) = installed else {
        match &row.current {
            Some(game) if game.build().is_some() => {
                button(ui, idle, primary("Install"), "", Action::Refresh);
            }
            Some(_) => {
                let system = if cfg!(windows) { "Windows" } else { "Linux" };
                ui.label(RichText::new(format!("Not on {system} yet")).color(DIM));
            }
            None => button(ui, idle, secondary("Try again"), "", Action::LookUp),
        }
        return action;
    };
    button(ui, idle, secondary("Uninstall"), "", Action::AskUninstall);
    if row.entry.is_some() {
        if has_update(row, installed) {
            button(ui, idle, primary("Update"), "", Action::Refresh);
        } else {
            let hint = "Look for an update and install it";
            button(ui, idle, secondary("Refresh"), hint, Action::Refresh);
        }
    }
    let play = if has_update(row, installed) {
        secondary("Play")
    } else {
        primary("Play")
    };
    // Looking for an update doesn't touch the files.
    let playable = !running && matches!(row.job, None | Some(Job::Checking));
    button(ui, playable, play, "", Action::Play);
    action
}

fn show_status(ui: &mut Ui, row: &Row, installed: Option<&Installed>) {
    match &row.job {
        Some(Job::Checking) => {
            ui.label(RichText::new("Checking for updates...").color(DIM));
            return;
        }
        Some(Job::Removing) => {
            ui.label(RichText::new("Uninstalling...").color(DIM));
            return;
        }
        Some(Job::Installing(step)) => {
            let megabytes = |bytes: u64| bytes as f64 / 1_000_000.0;
            let (fraction, text) = match *step {
                Step::Downloading {
                    done,
                    total: Some(total),
                } if total > 0 => (
                    done as f32 / total as f32,
                    format!("{:.1} of {:.1} MB", megabytes(done), megabytes(total)),
                ),
                Step::Downloading { done, .. } => (0.0, format!("{:.1} MB", megabytes(done))),
                Step::Unpacking => (1.0, "Unpacking...".into()),
            };
            ui.add(ProgressBar::new(fraction).desired_height(8.0).fill(ACCENT));
            ui.label(RichText::new(text).color(DIM));
            return;
        }
        None => {}
    }
    if row.process.is_some() {
        ui.label(RichText::new("Running").color(ACCENT));
    }
    match &row.note {
        Some(Note::Info(text)) => _ = ui.label(RichText::new(text).color(DIM)),
        Some(Note::Error(text)) => _ = ui.colored_label(BAD, text),
        None if row.entry.is_none() && installed.is_some() => {
            ui.label(RichText::new("Not in the online list right now").color(DIM));
        }
        None => {}
    }
}

fn has_update(row: &Row, installed: &Installed) -> bool {
    // Any other version counts, so a bad release can be rolled back.
    row.current
        .as_ref()
        .is_some_and(|game| game.version != installed.version && game.build().is_some())
}

fn version_text(row: &Row, installed: Option<&Installed>) -> String {
    match (installed, &row.current) {
        (Some(old), Some(game)) if has_update(row, old) => {
            format!("{}, {} available", old.version, game.version)
        }
        (Some(old), _) => old.version.clone(),
        (None, Some(game)) => game.version.clone(),
        (None, None) => String::new(),
    }
}

fn primary(text: &'static str) -> Button<'static> {
    Button::new(RichText::new(text).color(ON_ACCENT).strong()).fill(ACCENT)
}

fn secondary(text: &'static str) -> Button<'static> {
    Button::new(text)
}

fn to_color_image(bytes: &[u8]) -> Option<egui::ColorImage> {
    let image = install::read_icon(bytes).ok()?;
    let size = [image.width() as usize, image.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(
        size,
        image.as_raw(),
    ))
}

fn load_texture(ctx: &egui::Context, id: &str, image: egui::ColorImage) -> TextureHandle {
    let options = TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    ctx.load_texture(format!("icon-{id}"), image, options)
}

fn apply_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.spacing.button_padding = vec2(14.0, 8.0);
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.interaction.selectable_labels = false;
        for (text_style, font) in &mut style.text_styles {
            if matches!(text_style, egui::TextStyle::Body | egui::TextStyle::Button) {
                font.size = 14.5;
            }
        }
        let visuals = &mut style.visuals;
        visuals.panel_fill = BACKGROUND;
        visuals.window_fill = CARD;
        visuals.window_stroke = Stroke::new(1.0, LINE);
        visuals.window_corner_radius = CornerRadius::same(12);
        visuals.extreme_bg_color = LINE;
        visuals.selection.bg_fill = ACCENT;
        visuals.selection.stroke = Stroke::new(1.0, ON_ACCENT);
        let widgets = &mut visuals.widgets;
        for widget in [
            &mut widgets.noninteractive,
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            widget.corner_radius = CornerRadius::same(7);
            widget.fg_stroke = Stroke::new(1.0, TEXT);
        }
        widgets.inactive.weak_bg_fill = LINE;
        widgets.inactive.bg_fill = LINE;
        widgets.hovered.weak_bg_fill = Color32::from_rgb(0x40, 0x45, 0x4f);
        widgets.hovered.bg_stroke = Stroke::new(1.0, DIM);
        widgets.active.weak_bg_fill = Color32::from_rgb(0x2b, 0x2f, 0x36);
    });
}

/// Shown in place of the app when it can't start.
pub struct StartError(pub String);

impl eframe::App for StartError {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.centered_and_justified(|ui| ui.label(RichText::new(&self.0).size(18.0)));
        });
    }
}
