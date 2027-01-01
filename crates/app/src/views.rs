//! Draws the interface from a model and reports what the user did.
//!
//! Nothing here talks to the session. `draw` reads a [`Screen`], keeps
//! half-typed input in [`UiState`], and returns [`Action`]s for the caller
//! to carry out.

use std::path::PathBuf;
use std::time::Duration;

use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align, Align2, Button, CentralPanel, Color32, ComboBox, CornerRadius, FontId, Frame, Layout,
    Margin, Panel, Popup, PopupCloseBehavior, Rect, RichText, ScrollArea, Sense, Slider, Stroke,
    StrokeKind, TextEdit, Ui, Vec2, WidgetInfo, WidgetType,
};
use egui_phosphor::regular as icon;
use flowerchat_client::audio::{AudioDevice, AudioDevices};
use flowerchat_client::session::{ConnectionState, FileId, Route, ShareCodec};
use flowerchat_protocol::{PeerId, RoomInfo};

use crate::markdown;
use crate::model::{
    Directory, Entry, EntryKind, FileState, OwnShare, PeerRow, RoomModel, SharedFile, Watching,
};
use crate::palettes;
use crate::pictures::{Thumb, Thumbs};
use crate::screen::{Choice, Choices, Picked};
use crate::settings::{DeviceChoice, MAX_RECEIVE_BUFFER_MS, SendMode, Settings};
use crate::talk::GlobalKey;
use crate::theme::{self, Palette, muted, strong};
use crate::timeline::{self, Row};

const SIDE_WIDTH: f32 = 232.0;
/// The narrowest a column at the side of the window can be dragged.
const SIDE_NARROWEST: f32 = 180.0;
/// What the columns at the sides leave the middle of the window, however
/// wide they are dragged.
const MIDDLE_AT_LEAST: f32 = 300.0;
/// The left column while a screen is open: it holds the list of people too.
const STREAM_SIDE_WIDTH: f32 = 264.0;
const CHAT_WIDTH: f32 = 300.0;
/// Height of the bars above and below a shared screen.
const BAR_HEIGHT: f32 = 44.0;
const AUDIO_WIDTH: f32 = 280.0;
/// The narrowest the audio settings, or the chat beside a screen, can be
/// dragged.
const AUDIO_NARROWEST: f32 = 240.0;
const BIG_BUTTON_HEIGHT: f32 = 30.0;
const ICON_SIZE: f32 = 16.0;
/// Width of the panel that asks what to share, where the window has room.
const PICKER_WIDTH: f32 = 480.0;
/// Width of each of the boxes that hold a setting of a share. They stand
/// under one another.
const SHARE_BOX_WIDTH: f32 = 180.0;
/// Width of the card with those settings, opened beside the button that
/// shares.
const SHARE_SETTINGS_WIDTH: f32 = 290.0;
/// Width of the card that shows how a message is written.
const WRITING_WIDTH: f32 = 440.0;
/// Height of a row in the panel and in the list of palettes.
const CHOICE_HEIGHT: f32 = 28.0;
/// Width of the list of palettes.
const PALETTES_WIDTH: f32 = 230.0;
/// Height of a room in the list of rooms, and of a person under it.
const ROOM_HEIGHT: f32 = 28.0;
const MEMBER_HEIGHT: f32 = 24.0;
/// How far in from a room's left edge the people in it start.
const MEMBER_INDENT: f32 = 29.0;
/// Width of the button on someone's row that opens the screen they share.
const WATCH_WIDTH: f32 = 52.0;
/// Width of what a right-click on someone shows about them.
const PERSON_WIDTH: f32 = 230.0;
/// The tallest the field for a message grows before it scrolls.
const DRAFT_HEIGHT: f32 = 132.0;
/// The widest the card of a shared file gets.
const FILE_WIDTH: f32 = 380.0;
/// The largest a picture is drawn in the chat.
const PICTURE_AT_MOST: Vec2 = Vec2::new(420.0, 300.0);

pub enum Screen<'a> {
    /// Not in a room. `connecting` is set while a join is under way, and
    /// `error` holds why the last attempt or session ended, if it failed.
    Lobby {
        connecting: bool,
        error: Option<&'a str>,
        /// Microphone level from 0 (silent) to 1 (full scale).
        mic_level: f32,
    },
    Room(&'a RoomModel),
}

/// What the views show that belongs to the machine and not to a room.
pub struct Env<'a> {
    /// The audio devices that are plugged in.
    pub devices: &'a AudioDevices,
    /// Where the system-wide push-to-talk shortcut stands.
    pub global_key: GlobalKey,
    /// Whether the microphone is let out right now, as far as the choice
    /// between open mic and push-to-talk goes.
    pub transmitting: bool,
    /// The latest frame of the screen being watched, once there is one.
    pub picture: Option<Picture>,
    /// The codecs this machine can share a screen in, and for each whether
    /// its processor would have to encode it.
    pub codecs: &'a [ShareCodec],
    /// Whether the desktop asks what to share, and not this window.
    pub desktop_asks: bool,
    /// The server's rooms and who is in them, as far as it has said.
    pub rooms: &'a Directory,
    /// The pictures of the chat, as far as they have been read.
    pub thumbs: &'a Thumbs,
}

/// A frame of a shared screen, ready to draw.
#[derive(Debug, Clone, Copy)]
pub struct Picture {
    pub texture: egui::TextureId,
    /// Width and height in pixels.
    pub size: Vec2,
}

/// Input that lives between frames but is not part of the room.
#[derive(Debug, Clone, Default)]
pub struct UiState {
    pub name: String,
    pub room: String,
    pub server: String,
    /// The invite token, or a link that carries it, for a server that only
    /// lets invited people in. Empty for one that is open.
    pub invite: String,
    /// The name of a room that is not in the list, while it is being typed.
    pub other_room: String,
    pub chat_draft: String,
    /// Which part of the room a narrow window shows.
    pub tab: Tab,
    /// The audio panel's choices. The caller watches these for changes.
    pub settings: Settings,
    /// Set while the next key press is to become the push-to-talk key.
    pub capturing_key: bool,
    /// The receive buffer while its slider is being dragged. It becomes a
    /// setting when the slider is let go.
    pub buffer_draft: Option<u32>,
    /// What the column beside a shared screen shows.
    pub beside_screen: Beside,
    /// Whether the shared screen fills the window.
    pub maximized: bool,
    /// Whether the chat is open beside a screen that fills the window.
    pub chat_while_maximized: bool,
    /// Whether the shared screen is shown in a window of its own. The
    /// caller draws that window.
    pub popped_out: bool,
    /// How many chat messages had arrived when the end of the chat was last
    /// on screen.
    pub messages_seen: usize,
    /// Set when the chat is to go to its end, wherever it was scrolled to.
    pub chat_to_end: bool,
    /// How tall, in pixels of the display, the shared screen was last
    /// drawn. The caller asks for frames of about that size.
    pub picture_height: Option<u32>,
    /// What there is to share, while the user is being asked which. The
    /// caller puts it here and keeps it current, on systems that leave
    /// the asking to us.
    pub share_choices: Option<Choices>,
    /// Whether the card with the settings of a share is open.
    pub share_settings_open: bool,
}

/// What the column beside a shared screen shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Beside {
    #[default]
    Chat,
    Audio,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    People,
    Chat,
    Screens,
    Audio,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Join with the name, room and server in [`UiState`]. From inside a
    /// room, that means leaving it for the other.
    Join,
    Leave,
    SetMuted(bool),
    SetDeafened(bool),
    SetPeerVolume {
        id: PeerId,
        volume: f32,
    },
    /// The same for the sound of a peer's shared screen.
    SetStreamVolume {
        id: PeerId,
        volume: f32,
    },
    SendChat(String),
    /// Let the user pick files and share them with the room.
    AttachFiles,
    /// Share these files with the room.
    ShareFiles(Vec<PathBuf>),
    /// Fetch a file a peer shares, to where downloads go.
    FetchFile {
        from: PeerId,
        id: FileId,
    },
    /// Put a picture that was fetched to be shown where downloads go.
    KeepFile {
        from: PeerId,
        id: FileId,
    },
    /// Show where a file is, in the system's file manager.
    RevealFile(PathBuf),
    /// Open a picture in whatever the system shows pictures with.
    OpenFile(PathBuf),
    /// Play a sound on the chosen speakers.
    TestSpeakers,
    /// Let the user pick a screen and share it.
    ShareScreen,
    /// Share this one of [`UiState::share_choices`].
    Share(Picked),
    /// Share none of them after all.
    ShareNothing,
    StopSharing,
    /// Open this peer's shared screen, in place of any other.
    Watch(PeerId),
    StopWatching,
}

/// Whether the push-to-talk key chosen in the window is being held. Typing
/// that key into a text field does not count.
pub fn talk_key_down(ctx: &egui::Context, state: &UiState) -> bool {
    let Some(key) = state.settings.talk_key() else {
        return false;
    };
    !state.capturing_key && !ctx.text_edit_focused() && ctx.input(|input| input.key_down(key))
}

pub fn draw(ui: &mut Ui, screen: Screen<'_>, env: &Env<'_>, state: &mut UiState) -> Vec<Action> {
    let mut actions = Vec::new();
    theme::set_palette(state.settings.palette());
    if theme::install(ui.ctx()) {
        // The fonts are not usable until the next frame.
        ui.ctx().request_repaint();
        return actions;
    }
    let wide = ui.available_width() >= theme::NARROW_BELOW;
    match screen {
        Screen::Lobby {
            connecting,
            error,
            mic_level,
        } if wide => {
            side_panel(ui).show(ui, |ui| {
                Panel::bottom("who")
                    .resizable(false)
                    .frame(Frame::new().inner_margin(Margin {
                        top: 12,
                        ..Margin::ZERO
                    }))
                    .show(ui, |ui| who_and_where(ui, connecting, error, state));
                CentralPanel::no_frame().show(ui, |ui| {
                    app_name(ui, &mut state.settings);
                    ui.add_space(6.0);
                    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                        rooms_to_join(ui, connecting, env, state, &mut actions);
                    });
                });
            });
            audio_side(ui, env, state, &mut actions, Some(mic_level));
            CentralPanel::default().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space((ui.available_height() / 2.0 - 40.0).max(0.0));
                    ui.set_max_width(360.0);
                    ui.label(strong("Not in a room").size(15.0));
                    ui.label(muted(
                        "Pick a room on the left to join it. The audio panel on the right \
                         already works, so you can check your microphone first.",
                    ));
                });
            });
        }
        Screen::Lobby {
            connecting, error, ..
        } => {
            CentralPanel::default()
                .frame(
                    Frame::new()
                        .fill(theme::colors().background)
                        .inner_margin(20),
                )
                .show(ui, |ui| {
                    ui.set_max_width(320.0);
                    app_name(ui, &mut state.settings);
                    ui.add_space(6.0);
                    ScrollArea::vertical().show(ui, |ui| {
                        rooms_to_join(ui, connecting, env, state, &mut actions);
                        ui.add_space(14.0);
                        who_and_where(ui, connecting, error, state);
                    });
                });
        }
        Screen::Room(room) => {
            if room.watching.is_none() {
                state.maximized = false;
                state.popped_out = false;
            }
            match &room.watching {
                Some(watching) if wide && state.maximized => {
                    room_maximized(ui, room, watching, env, state, &mut actions);
                }
                Some(watching) if wide => {
                    room_stream(ui, room, watching, env, state, &mut actions);
                }
                _ if wide => room_wide(ui, room, env, state, &mut actions),
                _ => room_narrow(ui, room, env, state, &mut actions),
            }
            if let Some(choices) = state.share_choices.take() {
                share_picker(ui, room, &choices, env, &mut state.settings, &mut actions);
                state.share_choices = Some(choices);
            }
            // Files dropped anywhere on the window are for the room.
            let dropped: Vec<PathBuf> = ui.input(|input| {
                let files = input.raw.dropped_files.iter();
                files.map(|file| file.path().to_owned()).collect()
            });
            if !dropped.is_empty() {
                actions.push(Action::ShareFiles(dropped));
            }
            if ui.input(|input| !input.raw.hovered_files.is_empty()) {
                drop_hint(ui, &room.room);
            }
        }
    }
    actions
}

// --- Lobby -----------------------------------------------------------------

/// The rooms of the server, to join with a click, and a field for one that
/// is not among them. A server that names no rooms gets the field alone.
fn rooms_to_join(
    ui: &mut Ui,
    connecting: bool,
    env: &Env<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
) {
    let named = !state.name.trim().is_empty() && !state.server.trim().is_empty();
    let ready = named && !connecting;
    match env.rooms.rooms() {
        Some(rooms) => {
            room_list(ui, rooms, None, false, ready, state, actions);
            ui.add_space(6.0);
            let mut other = std::mem::take(&mut state.other_room);
            if room_field(ui, &mut other, "Another room", ready) {
                state.room = other.trim().to_owned();
                actions.push(Action::Join);
            } else {
                state.other_room = other;
            }
        }
        None => {
            ui.label(heading("Room"));
            let mut room = std::mem::take(&mut state.room);
            let join = room_field(ui, &mut room, "", ready);
            state.room = room;
            if join {
                actions.push(Action::Join);
            }
            // Why there is a field and no list, unless it is that the
            // server is still to answer or has no rooms of its own.
            if let Directory::Unavailable(reason) = env.rooms {
                ui.add_space(2.0);
                ui.label(muted(format!("No list of rooms. {reason}")));
            }
        }
    }
    ui.add_space(4.0);
    if connecting {
        ui.label(muted(format!("Joining {}…", state.room.trim())));
    } else if !named {
        ui.label(muted("Enter a name below to join."));
    }
}

/// A field for the name of a room with the button that joins it. Returns
/// whether to join.
fn room_field(ui: &mut Ui, room: &mut String, hint: &str, enabled: bool) -> bool {
    let mut join = false;
    ui.add_enabled_ui(enabled, |ui| {
        row(ui, theme::CONTROL_HEIGHT, |ui| {
            let filled = !room.trim().is_empty();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let button = Button::new(strong("Join").color(theme::colors().on_accent))
                    .fill(theme::colors().accent);
                join |= ui.add_enabled(filled, button).clicked();
                let field = ui.add(
                    TextEdit::singleline(room)
                        .hint_text(hint)
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(8, 5)),
                );
                join |= filled
                    && field.lost_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter));
            });
        });
    });
    join
}

/// The name to go by, and the server with its invite: what stays the same
/// from one room to the next.
fn who_and_where(ui: &mut Ui, connecting: bool, error: Option<&str>, state: &mut UiState) {
    if let Some(error) = error {
        ui.label(
            RichText::new(error)
                .size(theme::SMALL)
                .color(theme::colors().warn),
        );
        ui.add_space(8.0);
    }
    ui.add_enabled_ui(!connecting, |ui| {
        // The invite is as good as a password, and is hidden like one.
        for (label, value, secret) in [
            ("Name", &mut state.name, false),
            ("Server", &mut state.server, false),
            ("Invite", &mut state.invite, true),
        ] {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(heading(label));
            ui.add(
                TextEdit::singleline(value)
                    .password(secret)
                    .hint_text(if secret {
                        "If the server asks for one"
                    } else {
                        ""
                    })
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(8, 5)),
            );
            ui.add_space(6.0);
        }
    });
}

// --- The list of rooms ------------------------------------------------------

/// A small heading in capitals, over a part of a side column.
fn heading(text: &str) -> RichText {
    RichText::new(text.to_uppercase())
        .family(theme::semibold())
        .size(theme::TINY)
        .color(theme::colors().muted)
}

/// The rooms with the people in each. A click on a room other than
/// `current`, the one we are in, asks to join it. Of the people in that one
/// more is known than their names, and `transmitting` says whether our own
/// microphone is let out.
fn room_list(
    ui: &mut Ui,
    rooms: &[RoomInfo],
    current: Option<&RoomModel>,
    transmitting: bool,
    enabled: bool,
    state: &mut UiState,
    actions: &mut Vec<Action>,
) {
    ui.label(heading("Rooms"));
    ui.spacing_mut().item_spacing.y = 2.0;
    for room in rooms {
        let ours = current.filter(|current| current.room == room.name);
        let here = ours.is_some();
        if room_row(ui, &room.name, here, enabled && !here).clicked() {
            state.room = room.name.clone();
            actions.push(Action::Join);
        }
        match ours {
            Some(ours) => people_list(ui, ours, transmitting, MEMBER_INDENT, actions),
            None => {
                for peer in &room.peers {
                    member_row(ui, &Member::elsewhere(&peer.name));
                }
            }
        }
    }
}

/// A room in the list: lit up while the pointer is on it, and more so if
/// it is the one we are in.
fn room_row(ui: &mut Ui, name: &str, here: bool, enabled: bool) -> egui::Response {
    let colors = theme::colors();
    let size = Vec2::new(ui.available_width(), ROOM_HEIGHT);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, name));
    let pointed = enabled && response.hovered();
    let painter = ui.painter_at(rect);
    if here || pointed {
        let fill = if here {
            colors.control_hover
        } else {
            colors.control
        };
        painter.rect_filled(rect, CornerRadius::same(theme::RADIUS), fill);
    }
    let ink = if here || pointed {
        colors.text
    } else {
        colors.muted
    };
    painter.text(
        rect.left_center() + Vec2::new(8.0, 0.0),
        Align2::LEFT_CENTER,
        icon::SPEAKER_HIGH,
        FontId::proportional(ICON_SIZE),
        ink,
    );
    let font = if here {
        FontId::new(theme::BODY, theme::semibold())
    } else {
        FontId::proportional(theme::BODY)
    };
    painter.text(
        rect.left_center() + Vec2::new(32.0, 0.0),
        Align2::LEFT_CENTER,
        name,
        font,
        ink,
    );
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// What is known of the voice of someone in the list of rooms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Voice {
    /// In a room we are not in, of which the server tells the names only.
    Unknown,
    Quiet,
    Speaking,
    Muted,
    /// In our room, and not connected to us, or not yet.
    Unconnected,
}

/// Someone in the list of rooms, and how to draw their row.
struct Member<'a> {
    name: &'a str,
    voice: Voice,
    /// Whether this is ourselves.
    you: bool,
    /// How far in from the left the row starts.
    indent: f32,
    /// Room kept free at the right end, for what the caller draws there.
    reserved: f32,
    /// Whether the row answers to the pointer.
    clickable: bool,
}

impl<'a> Member<'a> {
    /// Someone in a room we are not in.
    fn elsewhere(name: &'a str) -> Self {
        Self {
            name,
            voice: Voice::Unknown,
            you: false,
            indent: MEMBER_INDENT,
            reserved: 0.0,
            clickable: false,
        }
    }
}

/// Someone in a room of the list: their initial on a disc of a colour that
/// is theirs by their name, and the name. Whoever speaks gets a ring around
/// the disc, and whoever is muted a struck-out microphone.
fn member_row(ui: &mut Ui, member: &Member<'_>) -> egui::Response {
    const DISCS: [Color32; 6] = [
        Color32::from_rgb(0x58, 0x65, 0xF2),
        Color32::from_rgb(0x2D, 0x8A, 0x55),
        Color32::from_rgb(0xC2, 0x5B, 0x1A),
        Color32::from_rgb(0xC9, 0x3C, 0x86),
        Color32::from_rgb(0xD0, 0x3A, 0x3E),
        Color32::from_rgb(0x2B, 0x7F, 0xB8),
    ];
    let colors = theme::colors();
    let name = member.name;
    let size = Vec2::new(ui.available_width(), MEMBER_HEIGHT);
    let (sense, kind) = if member.clickable {
        (Sense::click(), WidgetType::Button)
    } else {
        (Sense::hover(), WidgetType::Label)
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| WidgetInfo::labeled(kind, true, name));
    let painter = ui.painter_at(rect);
    if member.clickable && (response.hovered() || response.context_menu_opened()) {
        painter.rect_filled(rect, CornerRadius::same(theme::RADIUS), colors.control);
    }
    // Someone we have no connection to is drawn fainter.
    let faint = if member.voice == Voice::Unconnected {
        0.45
    } else {
        1.0
    };
    let sum: usize = name.bytes().map(usize::from).sum();
    let centre = rect.left_center() + Vec2::new(member.indent + 12.0, 0.0);
    let disc = DISCS[sum % DISCS.len()].gamma_multiply(faint);
    painter.circle_filled(centre, 9.0, disc);
    if member.voice == Voice::Speaking {
        painter.circle_stroke(centre, 11.0, Stroke::new(2.0, colors.accent));
    }
    let initial: String = name
        .trim()
        .chars()
        .next()
        .map(|first| first.to_uppercase().collect())
        .unwrap_or_default();
    painter.text(
        centre,
        Align2::CENTER_CENTER,
        initial,
        FontId::new(theme::TINY, theme::semibold()),
        Color32::WHITE.gamma_multiply(faint),
    );

    let mut right = rect.right() - member.reserved;
    if member.voice == Voice::Muted {
        painter.text(
            egui::pos2(right - 4.0, rect.center().y),
            Align2::RIGHT_CENTER,
            icon::MICROPHONE_SLASH,
            FontId::proportional(14.0),
            colors.warn,
        );
        right -= 22.0;
    }
    let (font, ink) = match member.voice {
        Voice::Speaking => (FontId::new(theme::SMALL, theme::semibold()), colors.text),
        Voice::Unconnected => (FontId::proportional(theme::SMALL), colors.muted),
        _ => (FontId::proportional(theme::SMALL), colors.text),
    };
    // A long name stops short of what is at the right end of the row.
    let left = centre.x + 17.0;
    let space = Rect::from_min_max(
        egui::pos2(left, rect.top()),
        egui::pos2(right.max(left), rect.bottom()),
    );
    let names = painter.with_clip_rect(space);
    let written = names.text(
        egui::pos2(left, rect.center().y),
        Align2::LEFT_CENTER,
        name,
        font,
        ink,
    );
    if member.you {
        names.text(
            egui::pos2(written.right() + 5.0, rect.center().y),
            Align2::LEFT_CENTER,
            "(you)",
            FontId::proportional(theme::TINY),
            colors.muted,
        );
    }
    response
}

/// The people in the room we are in, ourselves first: who speaks, who is
/// muted, and who shares a screen, with a button to watch it. The rest
/// about someone is a right-click away.
fn people_list(
    ui: &mut Ui,
    room: &RoomModel,
    transmitting: bool,
    indent: f32,
    actions: &mut Vec<Action>,
) {
    let me = &room.me;
    let voice = if me.muted {
        Voice::Muted
    } else if me.speaking && transmitting {
        Voice::Speaking
    } else {
        Voice::Quiet
    };
    member_row(
        ui,
        &Member {
            name: &me.name,
            voice,
            you: true,
            indent,
            reserved: 0.0,
            clickable: false,
        },
    );
    for peer in &room.peers {
        peer_row(ui, room, peer, indent, actions);
    }
}

/// One of the others in our room.
fn peer_row(ui: &mut Ui, room: &RoomModel, peer: &PeerRow, indent: f32, actions: &mut Vec<Action>) {
    let colors = theme::colors();
    let watched = room.watching.as_ref().is_some_and(|w| w.id == peer.id);
    let voice = if !peer.connected() {
        Voice::Unconnected
    } else if peer.muted {
        Voice::Muted
    } else if peer.speaking {
        Voice::Speaking
    } else {
        Voice::Quiet
    };
    let reserved = match &peer.sharing {
        None => 0.0,
        Some(_) if watched => 24.0,
        Some(_) => WATCH_WIDTH + 6.0,
    };
    let response = member_row(
        ui,
        &Member {
            name: &peer.name,
            voice,
            you: false,
            indent,
            reserved,
            clickable: true,
        },
    );
    let rect = response.rect;
    if peer.sharing.is_some() && watched {
        // The screen that is open already.
        ui.painter().text(
            rect.right_center() - Vec2::new(4.0, 0.0),
            Align2::RIGHT_CENTER,
            icon::MONITOR,
            FontId::proportional(ICON_SIZE),
            colors.accent,
        );
    } else if peer.sharing.is_some() {
        let spot = Rect::from_min_max(
            egui::pos2(rect.right() - WATCH_WIDTH, rect.top() + 2.0),
            egui::pos2(rect.right(), rect.bottom() - 2.0),
        );
        // On top of the row, so that a click here is not one on the row.
        let button = ui.interact(spot, response.id.with("watch"), Sense::click());
        button.widget_info(|| {
            let label = format!("Watch {}'s screen", peer.name);
            WidgetInfo::labeled(WidgetType::Button, true, label)
        });
        let fill = if button.hovered() {
            colors.accent.gamma_multiply(0.85)
        } else {
            colors.accent
        };
        ui.painter()
            .rect_filled(spot, CornerRadius::same(theme::RADIUS), fill);
        ui.painter().text(
            spot.center(),
            Align2::CENTER_CENTER,
            "Watch",
            FontId::new(theme::SMALL, theme::semibold()),
            colors.on_accent,
        );
        if button
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            actions.push(Action::Watch(peer.id));
        }
    }
    person_menu(&response, peer, actions);
}

/// What a right-click on someone shows: how the connection to them is
/// doing, and how loud they are played.
fn person_menu(response: &egui::Response, peer: &PeerRow, actions: &mut Vec<Action>) {
    Popup::context_menu(response)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .frame(popup_frame().inner_margin(Margin::symmetric(12, 10)))
        .width(PERSON_WIDTH)
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(peer_name(peer));
            ui.add_space(2.0);
            let stats = &peer.stats;
            kv(ui, "Status", status(peer).text());
            kv(ui, "Route", route(peer));
            kv(ui, "Delay", millis(stats.round_trip_ms));
            kv(ui, "Loss", percent(stats.loss_percent));
            kv(ui, "Jitter", millis(stats.jitter_ms));
            kv(ui, "Receiving", kbps(stats.receiving_kbps));
            if peer.connected() {
                ui.add_space(4.0);
                row(ui, 20.0, |ui| {
                    ui.label(muted("Volume"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        volume_rtl(ui, peer, 110.0, actions);
                    });
                });
            }
        });
}

// --- Room, wide -------------------------------------------------------------

fn room_wide(
    ui: &mut Ui,
    room: &RoomModel,
    env: &Env<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
) {
    side_panel(ui).show(ui, |ui| {
        Panel::bottom("me")
            .resizable(false)
            .frame(Frame::new().inner_margin(Margin {
                top: 12,
                ..Margin::ZERO
            }))
            .show(ui, |ui| {
                me_block(ui, room, env, state, true, actions);
            });
        // Above that and always in sight, however long the list of rooms.
        Panel::bottom("stay")
            .resizable(false)
            .frame(Frame::new().inner_margin(Margin {
                top: 8,
                ..Margin::ZERO
            }))
            .show(ui, |ui| {
                row(ui, theme::CONTROL_HEIGHT, |ui| {
                    ui.label(muted("In room"));
                    ui.label(RichText::new(clock(room.in_room)).size(theme::SMALL));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Leave").clicked() {
                            actions.push(Action::Leave);
                        }
                    });
                });
            });
        CentralPanel::no_frame().show(ui, |ui| {
            app_name(ui, &mut state.settings);
            ui.add_space(6.0);
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                // The rooms, to go from this one to another with a click,
                // and under this one the people in it. Without a list, the
                // name of this one over them.
                ui.scope(|ui| match env.rooms.rooms() {
                    Some(rooms) => {
                        let transmitting = env.transmitting;
                        room_list(ui, rooms, Some(room), transmitting, true, state, actions);
                    }
                    None => {
                        ui.add_space(4.0);
                        ui.label(theme::title(&room.room));
                        ui.add_space(4.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        people_list(ui, room, env.transmitting, 0.0, actions);
                    }
                });
                ui.add_space(8.0);
                kv(ui, "Server", &room.server);
                kv(ui, "Status", "Connected");
                kv(ui, "People", (room.peers.len() + 1).to_string());
            });
        });
    });

    audio_side(ui, env, state, actions, None);

    CentralPanel::default()
        .frame(
            Frame::new()
                .fill(theme::colors().background)
                .inner_margin(Margin::symmetric(16, 12)),
        )
        .show(ui, |ui| {
            Panel::top("room-header")
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::new().inner_margin(Margin {
                    bottom: 6,
                    ..Margin::ZERO
                }))
                .show(ui, |ui| {
                    row(ui, 20.0, |ui| {
                        ui.label(strong(&room.room));
                        ui.add(egui::Label::new(muted(headcount(room))).truncate());
                    });
                });
            chat(ui, room, env, state, actions, false);
        });
}

// --- Room, narrow -----------------------------------------------------------

fn room_narrow(
    ui: &mut Ui,
    room: &RoomModel,
    env: &Env<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
) {
    let bar = |margin: Margin| {
        Frame::new()
            .fill(theme::colors().panel)
            .inner_margin(margin)
    };

    Panel::top("header")
        .resizable(false)
        .frame(bar(Margin::symmetric(12, 8)))
        .show(ui, |ui| {
            row(ui, theme::CONTROL_HEIGHT, |ui| {
                // The buttons are placed first, from the right, so that it
                // is the status that gives way when space runs out.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if ui.button("Leave").clicked() {
                        actions.push(Action::Leave);
                    }
                    let audio = state.tab == Tab::Audio;
                    if ui.add(tab_button("Audio", audio)).clicked() {
                        state.tab = if audio { Tab::People } else { Tab::Audio };
                    }
                    palette_picker(ui, &mut state.settings);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.label(strong(&room.room).size(15.0));
                        let status = format!(
                            "Connected · {} · {}",
                            room.peers.len() + 1,
                            clock(room.in_room)
                        );
                        ui.add(egui::Label::new(muted(status)).truncate());
                    });
                });
            });
            row(ui, theme::CONTROL_HEIGHT, |ui| {
                let chat = match unread(room, state) {
                    0 => "Chat".to_owned(),
                    new => format!("Chat · {new} new"),
                };
                let screens = match room.sharing_count() {
                    0 => "Screens".to_owned(),
                    shared => format!("Screens · {shared}"),
                };
                for (tab, label) in [
                    (Tab::People, "People"),
                    (Tab::Chat, chat.as_str()),
                    (Tab::Screens, screens.as_str()),
                ] {
                    if ui.add(tab_button(label, state.tab == tab)).clicked() {
                        state.tab = tab;
                    }
                }
            });
        });

    Panel::bottom("me")
        .resizable(false)
        .frame(bar(Margin::symmetric(12, 10)))
        // The Screens tab has what a wider window shows here about sharing.
        .show(ui, |ui| me_block(ui, room, env, state, false, actions));

    CentralPanel::default()
        .frame(
            Frame::new()
                .fill(theme::colors().background)
                .inner_margin(Margin::symmetric(12, 8)),
        )
        .show(ui, |ui| match state.tab {
            Tab::People => {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    people_rows(ui, room, 72.0, actions);
                });
            }
            Tab::Chat => chat(ui, room, env, state, actions, false),
            Tab::Screens => screens_tab(ui, room, env, state, actions),
            Tab::Audio => {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.add_space(4.0);
                    audio_stacked(ui, env, state, actions, None);
                });
            }
        });
}

/// The people in the room as a list, for where there is no room for the
/// table.
fn people_rows(ui: &mut Ui, room: &RoomModel, slider_width: f32, actions: &mut Vec<Action>) {
    let watched = room.watching.as_ref().map(|watching| watching.id);
    for peer in &room.peers {
        row(ui, 40.0, |ui| {
            indicator(ui, peer);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.label(peer_name(peer));
                    if peer.sharing.is_some() {
                        let tag = |text: &str| {
                            strong(text).size(theme::TINY).color(theme::colors().accent)
                        };
                        if watched == Some(peer.id) {
                            ui.label(tag("· sharing"));
                        } else {
                            let link = Button::new(tag("· watch screen")).frame(false);
                            if ui.add(link).clicked() {
                                actions.push(Action::Watch(peer.id));
                            }
                        }
                    }
                });
                ui.label(muted(summary_line(peer)));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Laid out from the right, so the slider comes out left of
                // its percentage.
                volume_rtl(ui, peer, slider_width, actions);
            });
        });
    }
}

// --- Room, with a shared screen open ----------------------------------------

/// The room around someone's shared screen.
fn room_stream(
    ui: &mut Ui,
    room: &RoomModel,
    watching: &Watching,
    env: &Env<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
) {
    let people = Panel::left("stream-people").frame(
        Frame::new()
            .fill(theme::colors().panel)
            .inner_margin(Margin::symmetric(14, 12)),
    );
    adjustable(people, ui, STREAM_SIDE_WIDTH, SIDE_NARROWEST).show(ui, |ui| {
        Panel::bottom("me")
            .resizable(false)
            .frame(Frame::new().inner_margin(Margin {
                top: 10,
                ..Margin::ZERO
            }))
            .show(ui, |ui| {
                me_block(ui, room, env, state, true, actions);
            });
        CentralPanel::no_frame().show(ui, |ui| {
            row(ui, 36.0, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Leave").clicked() {
                        actions.push(Action::Leave);
                    }
                    palette_picker(ui, &mut state.settings);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(strong(&room.room).size(15.0));
                        let status = format!(
                            "Connected · {} · {}",
                            room.peers.len() + 1,
                            clock(room.in_room)
                        );
                        ui.add(egui::Label::new(muted(status)).truncate());
                    });
                });
            });
            ui.add_space(6.0);
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                people_list(ui, room, env.transmitting, 0.0, actions);
            });
        });
    });

    let beside = Panel::right("beside-screen").frame(
        Frame::new()
            .fill(theme::colors().panel)
            .inner_margin(Margin::symmetric(14, 10)),
    );
    adjustable(beside, ui, CHAT_WIDTH, AUDIO_NARROWEST).show(ui, |ui| {
        Panel::top("beside-screen-tabs")
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(Margin {
                bottom: 8,
                ..Margin::ZERO
            }))
            .show(ui, |ui| {
                row(ui, theme::CONTROL_HEIGHT, |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (beside, label) in [(Beside::Chat, "Chat"), (Beside::Audio, "Audio")] {
                        let selected = state.beside_screen == beside;
                        if ui.add(tab_button(label, selected)).clicked() {
                            state.beside_screen = beside;
                        }
                    }
                });
            });
        match state.beside_screen {
            Beside::Chat => chat(ui, room, env, state, actions, false),
            Beside::Audio => {
                CentralPanel::no_frame().show(ui, |ui| {
                    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                        audio_stacked(ui, env, state, actions, None);
                    });
                });
            }
        }
    });

    let name = sharer_name(room, watching);
    let figures = StreamFigures::of(room, watching, state);
    CentralPanel::default()
        .frame(Frame::new().fill(theme::colors().background))
        .show(ui, |ui| {
            Panel::top("stage-header")
                .exact_size(BAR_HEIGHT)
                .resizable(false)
                .frame(Frame::new().inner_margin(Margin::symmetric(12, 0)))
                .show(ui, |ui| {
                    row(ui, BAR_HEIGHT, |ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let maximize = Button::new(icon_label(
                                icon::CORNERS_OUT,
                                "Maximize",
                                theme::colors().on_accent,
                                true,
                            ))
                            .fill(theme::colors().accent);
                            if ui.add(maximize).clicked() {
                                state.maximized = true;
                            }
                            pop_out_button(ui, state);
                            if ui.button("Stop watching").clicked() {
                                actions.push(Action::StopWatching);
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.label(strong(format!("{name}'s screen")));
                                let watchers = room.watchers_of(watching.id);
                                let text =
                                    format!("{} watching: {}", watchers.len(), watchers.join(", "));
                                ui.add(egui::Label::new(muted(text)).truncate());
                            });
                        });
                    });
                });
            Panel::bottom("stage-figures")
                .resizable(false)
                .frame(Frame::new().inner_margin(Margin::symmetric(16, 12)))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 24.0;
                    ui.columns(3, |columns| {
                        let [picture, delivery, sound] = columns else {
                            return;
                        };
                        stream_sound(sound, room, watching, &figures, actions);
                        figure_group(
                            picture,
                            "Picture",
                            &[
                                ("Resolution", &figures.resolution),
                                ("Frame rate", &figures.frame_rate),
                                ("Codec", &figures.codec),
                                ("Decoder", &figures.decoder),
                                ("Bitrate", &figures.bitrate),
                            ],
                        );
                        figure_group(
                            delivery,
                            "Delivery",
                            &[
                                ("Delay", &figures.delay),
                                ("Frames dropped", &figures.frames_dropped),
                                ("Packets lost", &figures.packets_lost),
                                ("Route", &figures.route),
                            ],
                        );
                    });
                });
            CentralPanel::no_frame().show(ui, |ui| stage(ui, &name, env.picture, state));
        });
}

/// The shared screen across the whole window, with the room reduced to a
/// bar above and a bar below.
fn room_maximized(
    ui: &mut Ui,
    room: &RoomModel,
    watching: &Watching,
    env: &Env<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
) {
    let bar = || {
        Frame::new()
            .fill(theme::colors().background)
            .inner_margin(Margin::symmetric(12, 0))
    };
    let name = sharer_name(room, watching);
    let figures = StreamFigures::of(room, watching, state);

    Panel::top("maximized-top")
        .exact_size(BAR_HEIGHT)
        .resizable(false)
        .frame(bar())
        .show(ui, |ui| {
            row(ui, BAR_HEIGHT, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let restore = Button::new(icon_label(
                        icon::CORNERS_IN,
                        "Restore",
                        theme::colors().text,
                        false,
                    ));
                    if ui.add(restore).clicked() {
                        state.maximized = false;
                    }
                    pop_out_button(ui, state);
                    if figures.sound
                        && let Some(peer) = room.peer(watching.id)
                    {
                        stream_volume_rtl(ui, peer, 90.0, actions);
                        ui.label(muted("Stream sound"));
                        ui.add_space(4.0);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        ui.label(strong(format!("{name}'s screen")));
                        let line = format!(
                            "{} · {} · {} by {} · {} · delay {} · {} frames dropped",
                            figures.resolution,
                            figures.frame_rate,
                            figures.codec,
                            figures.decoder,
                            figures.bitrate,
                            figures.delay,
                            figures.frames_dropped
                        );
                        ui.add(egui::Label::new(muted(line)).truncate());
                    });
                });
            });
        });

    Panel::bottom("maximized-bottom")
        .exact_size(BAR_HEIGHT)
        .resizable(false)
        .frame(bar())
        .show(ui, |ui| {
            row(ui, BAR_HEIGHT, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let me = &room.me;
                    let (label, glyph) = if me.deafened {
                        ("Undeafen", icon::SPEAKER_SLASH)
                    } else {
                        ("Deafen", icon::SPEAKER_HIGH)
                    };
                    if ui.add(toggle(glyph, label, me.deafened)).clicked() {
                        actions.push(Action::SetDeafened(!me.deafened));
                    }
                    let (label, glyph) = if me.muted {
                        ("Unmute", icon::MICROPHONE_SLASH)
                    } else {
                        ("Mute", icon::MICROPHONE)
                    };
                    if ui.add(toggle(glyph, label, me.muted)).clicked() {
                        actions.push(Action::SetMuted(!me.muted));
                    }
                    let open = state.chat_while_maximized;
                    if ui.add(tab_button("Chat", open)).clicked() {
                        state.chat_while_maximized = !open;
                    }
                    match unread(room, state) {
                        0 => {}
                        1 => drop(ui.label(muted("1 new message"))),
                        new => drop(ui.label(muted(format!("{new} new messages")))),
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for peer in room.peers.iter().filter(|peer| peer.connected()) {
                            indicator(ui, peer);
                            let color = if peer.muted {
                                theme::colors().warn
                            } else if peer.speaking {
                                theme::colors().text
                            } else {
                                theme::colors().muted
                            };
                            ui.label(RichText::new(&peer.name).color(color));
                            ui.add_space(10.0);
                        }
                    });
                });
            });
        });

    if state.chat_while_maximized {
        let panel = Panel::right("maximized-chat").frame(
            Frame::new()
                .fill(theme::colors().panel)
                .inner_margin(Margin::symmetric(14, 12)),
        );
        adjustable(panel, ui, CHAT_WIDTH, AUDIO_NARROWEST)
            .show(ui, |ui| chat(ui, room, env, state, actions, true));
    }

    CentralPanel::default()
        .frame(Frame::new().fill(theme::colors().stage))
        .show(ui, |ui| stage(ui, &name, env.picture, state));
}

/// What the Screens tab of a narrow window shows: the screen being
/// watched, what the others share, and our own share.
fn screens_tab(
    ui: &mut Ui,
    room: &RoomModel,
    env: &Env<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
) {
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        if let Some(watching) = &room.watching {
            let name = sharer_name(room, watching);
            let width = ui.available_width();
            let size = Vec2::new(width, (width * 9.0 / 16.0).round());
            ui.allocate_ui(size, |ui| stage(ui, &name, env.picture, state));
            let figures = StreamFigures::of(room, watching, state);
            for (key, value) in [
                ("Resolution", &figures.resolution),
                ("Frame rate", &figures.frame_rate),
                ("Decoder", &figures.decoder),
                ("Bitrate", &figures.bitrate),
                ("Delay", &figures.delay),
                ("Frames dropped", &figures.frames_dropped),
                ("Packets lost", &figures.packets_lost),
            ] {
                kv(ui, key, value.as_str());
            }
            if figures.sound
                && let Some(peer) = room.peer(watching.id)
            {
                row(ui, 20.0, |ui| {
                    ui.label(muted("Stream sound"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        stream_volume_rtl(ui, peer, 110.0, actions);
                    });
                });
            }
            ui.add_space(8.0);
        }

        ui.label(muted("Shared by others"));
        let watched = room.watching.as_ref().map(|watching| watching.id);
        let mut anyone = false;
        for peer in &room.peers {
            let Some(sharing) = &peer.sharing else {
                continue;
            };
            anyone = true;
            row(ui, 34.0, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if watched == Some(peer.id) {
                        if ui.button("Stop watching").clicked() {
                            actions.push(Action::StopWatching);
                        }
                    } else if watch_button(ui, peer).clicked() {
                        actions.push(Action::Watch(peer.id));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.label(peer_name(peer));
                        let text = format!(
                            "{} · {} fps",
                            resolution(sharing.width, sharing.height),
                            sharing.fps
                        );
                        ui.add(egui::Label::new(muted(text)).truncate());
                    });
                });
            });
        }
        if !anyone {
            ui.label("Nobody else is sharing a screen.");
        }
        ui.add_space(8.0);

        ui.label(muted("Your screen"));
        own_share_figures(ui, room);
        ui.add_space(2.0);
        share_button(ui, room, env, state, actions);
    });
}

fn sharer_name(room: &RoomModel, watching: &Watching) -> String {
    room.peer(watching.id)
        .map_or_else(|| format!("peer {}", watching.id), |peer| peer.name.clone())
}

/// Moves the shared screen into a window of its own, or back.
fn pop_out_button(ui: &mut Ui, state: &mut UiState) {
    let label = if state.popped_out {
        "Bring back"
    } else {
        "Pop out"
    };
    if ui.button(label).clicked() {
        state.popped_out = !state.popped_out;
    }
}

/// The shared screen itself, as large as fits the space available.
fn stage(ui: &mut Ui, name: &str, picture: Option<Picture>, state: &mut UiState) {
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, theme::colors().stage);
    let note = match picture {
        _ if state.popped_out => format!("{name}'s screen is in its own window"),
        Some(picture) => {
            state.picture_height = Some(draw_picture(ui, rect, picture));
            return;
        }
        None => {
            // Until a frame shows the shape of the picture, the usual
            // shape of a screen is assumed.
            let fitted = fit(rect, Vec2::new(16.0, 9.0));
            state.picture_height = Some(display_pixels(ui, fitted.height()));
            format!("Waiting for {name}'s screen…")
        }
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        note,
        FontId::proportional(theme::BODY),
        theme::colors().muted,
    );
}

/// Draws `picture` in the middle of `within`, as large as fits without
/// changing its shape. Returns how tall that is in pixels of the display.
pub fn draw_picture(ui: &Ui, within: Rect, picture: Picture) -> u32 {
    let fitted = fit(within, picture.size);
    let whole = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    ui.painter()
        .image(picture.texture, fitted, whole, egui::Color32::WHITE);
    display_pixels(ui, fitted.height())
}

/// The largest rectangle of the given shape that fits in the middle of
/// `within`.
fn fit(within: Rect, shape: Vec2) -> Rect {
    let shape = shape.max(Vec2::splat(1.0));
    let scale = (within.width() / shape.x).min(within.height() / shape.y);
    Rect::from_center_size(within.center(), shape * scale)
}

/// A length of the interface in pixels of the display.
fn display_pixels(ui: &Ui, length: f32) -> u32 {
    (length * ui.ctx().pixels_per_point()).ceil().max(0.0) as u32
}

/// The sound that comes with a shared screen: how loud to play it, and
/// what arrives.
fn stream_sound(
    ui: &mut Ui,
    room: &RoomModel,
    watching: &Watching,
    figures: &StreamFigures,
    actions: &mut Vec<Action>,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 2.0);
        ui.label(
            strong("Stream sound")
                .size(theme::SMALL)
                .color(theme::colors().muted),
        );
        ui.add_space(4.0);
        let Some(peer) = room.peer(watching.id) else {
            return;
        };
        if !figures.sound {
            ui.label(muted(format!("{} shares without sound", peer.name)));
            return;
        }
        row(ui, 18.0, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let width = ui.available_width() - 34.0 - ui.spacing().item_spacing.x;
                stream_volume_rtl(ui, peer, width, actions);
            });
        });
        kv(ui, "Codec", "Opus, stereo");
        kv(ui, "Bitrate", figures.sound_bitrate.as_str());
    });
}

/// The volume of a shared screen's sound, for layouts that place widgets
/// from the right: the percentage, and the slider left of it.
fn stream_volume_rtl(ui: &mut Ui, peer: &PeerRow, width: f32, actions: &mut Vec<Action>) {
    let text = format!("{:.0}%", peer.stream_volume * 100.0);
    ui.add_sized([34.0, 16.0], egui::Label::new(muted(text)));
    let mut volume = peer.stream_volume;
    ui.spacing_mut().slider_width = width.max(20.0);
    // The handle's size follows this height.
    ui.spacing_mut().interact_size.y = 18.0;
    let slider = egui::Slider::new(&mut volume, 0.0..=2.0).show_value(false);
    if ui.add(slider).changed() {
        actions.push(Action::SetStreamVolume {
            id: peer.id,
            volume,
        });
    }
}

/// A heading with labelled figures under it.
fn figure_group(ui: &mut Ui, heading: &str, figures: &[(&str, &str)]) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 2.0);
        ui.label(
            strong(heading)
                .size(theme::SMALL)
                .color(theme::colors().muted),
        );
        ui.add_space(4.0);
        for (key, value) in figures {
            kv(ui, key, *value);
        }
    });
}

/// A button for one of several views, lit while its view is the one shown.
fn tab_button<'a>(label: &str, selected: bool) -> Button<'a> {
    if selected {
        Button::new(strong(label)).fill(theme::colors().control_hover)
    } else {
        Button::new(RichText::new(label).color(theme::colors().muted))
            .fill(egui::Color32::TRANSPARENT)
    }
}

// --- Audio settings ---------------------------------------------------------

/// The audio settings in a column down the right of the window.
fn audio_side(
    ui: &mut Ui,
    env: &Env<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
    mic_level: Option<f32>,
) {
    let panel = Panel::right("side-audio").frame(
        Frame::new()
            .fill(theme::colors().panel)
            .inner_margin(Margin::symmetric(16, 14)),
    );
    adjustable(panel, ui, AUDIO_WIDTH, AUDIO_NARROWEST).show(ui, |ui| {
        ui.label(strong("Audio"));
        ui.add_space(8.0);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            audio_stacked(ui, env, state, actions, mic_level);
        });
    });
}

/// The audio settings in one column. `mic_level` adds a meter under the
/// microphone, for when nothing else shows that it works.
fn audio_stacked(
    ui: &mut Ui,
    env: &Env<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
    mic_level: Option<f32>,
) {
    device_pickers(ui, env, state, actions, mic_level);
    ui.add_space(10.0);
    microphone_processing(ui, state);
    ui.add_space(10.0);
    send_voice(ui, env, state);
    ui.add_space(10.0);
    receive_buffer(ui, state, true);
}

fn device_pickers(
    ui: &mut Ui,
    env: &Env<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
    mic_level: Option<f32>,
) {
    let settings = &mut state.settings;
    ui.spacing_mut().item_spacing.y = 4.0;
    ui.label(muted("Microphone"));
    let width = ui.available_width();
    device_picker(
        ui,
        "microphone",
        &mut settings.microphone,
        &env.devices.inputs,
        width,
    );
    if let Some(level) = mic_level {
        ui.add_space(2.0);
        meter(ui, level);
    }
    ui.add_space(6.0);
    ui.label(muted("Speakers"));
    row(ui, theme::CONTROL_HEIGHT, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if ui.button("Test").clicked() {
                actions.push(Action::TestSpeakers);
            }
            let width = ui.available_width();
            device_picker(
                ui,
                "speakers",
                &mut settings.speakers,
                &env.devices.outputs,
                width,
            );
        });
    });
}

/// A drop-down with the system default first and then every device.
fn device_picker(
    ui: &mut Ui,
    id: &str,
    choice: &mut Option<DeviceChoice>,
    devices: &[AudioDevice],
    width: f32,
) {
    let default = match devices.iter().find(|device| device.is_default) {
        Some(device) => format!("System default ({})", device.label),
        None => "System default".to_owned(),
    };
    let selected = match &*choice {
        None => default.clone(),
        Some(choice) => match devices.iter().find(|device| device.id == choice.id) {
            Some(device) => device.label.clone(),
            // No list at all means the devices could not be looked up.
            None if devices.is_empty() => choice.label.clone(),
            None => format!("{} (not connected)", choice.label),
        },
    };
    ComboBox::from_id_salt(id)
        .width(width)
        // Room for a dozen devices before the list starts to scroll.
        .height(12.0 * theme::CONTROL_HEIGHT)
        .selected_text(selected)
        .truncate()
        .show_ui(ui, |ui| {
            if ui.selectable_label(choice.is_none(), default).clicked() {
                *choice = None;
            }
            for device in devices {
                let chosen = choice.as_ref().is_some_and(|choice| choice.id == device.id);
                if ui.selectable_label(chosen, &device.label).clicked() {
                    *choice = Some(DeviceChoice::from(device));
                }
            }
        });
}

fn microphone_processing(ui: &mut Ui, state: &mut UiState) {
    let settings = &mut state.settings;
    option_rows(ui);
    ui.label(muted("Microphone processing"));
    for (on, label) in [
        (&mut settings.echo_cancellation, "Echo cancellation"),
        (&mut settings.noise_suppression, "Noise suppression"),
        (&mut settings.automatic_volume, "Automatic volume"),
    ] {
        if option(ui, *on, Mark::Check, label).clicked() {
            *on = !*on;
        }
    }
}

fn send_voice(ui: &mut Ui, env: &Env<'_>, state: &mut UiState) {
    option_rows(ui);
    ui.label(muted("Send voice"));
    let send = &mut state.settings.send;
    for (mode, label) in [
        (SendMode::Always, "Always (open mic)"),
        (SendMode::WhileKeyHeld, "While a key is held"),
    ] {
        if option(ui, *send == mode, Mark::Dot, label).clicked() {
            *send = mode;
        }
    }
    let push_to_talk = *send == SendMode::WhileKeyHeld;
    if !push_to_talk {
        state.capturing_key = false;
    }

    if state.capturing_key {
        let pressed = ui.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    ..
                } => Some(*key),
                _ => None,
            })
        });
        if let Some(key) = pressed {
            if key != egui::Key::Escape {
                state.settings.talk_key = Some(key.name().to_owned());
            }
            state.capturing_key = false;
        }
    }

    ui.add_enabled_ui(push_to_talk, |ui| {
        ui.spacing_mut().interact_size.y = theme::CONTROL_HEIGHT;
        row(ui, theme::CONTROL_HEIGHT, |ui| {
            // In line with the labels of the options above.
            ui.add_space(OPTION_MARK + OPTION_GAP);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let label = if state.capturing_key {
                    "Cancel"
                } else {
                    "Set key"
                };
                if ui.button(label).clicked() {
                    state.capturing_key = !state.capturing_key;
                }
                let key = state.settings.talk_key();
                let (text, color) = match key {
                    _ if state.capturing_key => ("Press a key…", theme::colors().text),
                    Some(key) => (key.name(), theme::colors().text),
                    None => ("No key set", theme::colors().muted),
                };
                readout(ui, text, color);
            });
        });
    });
    if push_to_talk {
        let note = match &env.global_key {
            GlobalKey::Off => None,
            GlobalKey::Registering => Some("Asking the system for a shortcut…".to_owned()),
            GlobalKey::Ready { trigger } if trigger.is_empty() => Some(
                "Works while this window has focus. For everywhere else, bind \
                 flowerchat's “push-to-talk” shortcut in your desktop's settings."
                    .to_owned(),
            ),
            GlobalKey::Ready { trigger } => Some(format!(
                "Works while this window has focus. Everywhere else: {trigger}."
            )),
            GlobalKey::SameKey => {
                Some("Works in every window, not only while this one has focus.".to_owned())
            }
            GlobalKey::Unavailable(reason) => Some(format!(
                "Works while this window has focus. Nowhere else, because {reason}."
            )),
        };
        if let Some(note) = note {
            ui.add_space(2.0);
            ui.label(muted(note));
        }
    }
}

/// `hint` adds a line on what the setting trades off.
fn receive_buffer(ui: &mut Ui, state: &mut UiState, hint: bool) {
    let mut value = state
        .buffer_draft
        .unwrap_or(state.settings.receive_buffer_ms);
    ui.spacing_mut().item_spacing.y = 2.0;
    row(ui, 18.0, |ui| {
        ui.label(muted("Receive buffer"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(format!("{value} ms")).size(theme::SMALL));
        });
    });
    ui.spacing_mut().slider_width = ui.available_width();
    // The handle's size follows this height.
    ui.spacing_mut().interact_size.y = 18.0;
    let slider = ui.add(Slider::new(&mut value, 0..=MAX_RECEIVE_BUFFER_MS).show_value(false));
    if slider.dragged() {
        state.buffer_draft = Some(value);
    } else if slider.drag_stopped() || slider.changed() {
        state.buffer_draft = None;
        state.settings.receive_buffer_ms = value;
    }
    if hint {
        ui.add_space(2.0);
        ui.label(muted("Lower means less delay. Raise it if voices cut out."));
    }
}

/// Spacing for a short list of checkboxes or radio buttons under a label.
fn option_rows(ui: &mut Ui) {
    ui.spacing_mut().item_spacing.y = 3.0;
}

const OPTION_MARK: f32 = 14.0;
const OPTION_GAP: f32 = 8.0;

/// What shows that an option is on.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    /// A checkbox: any number of these can be on.
    Check,
    /// A radio button: one of a group is on.
    Dot,
}

/// A checkbox or radio button with its label. The caller changes the value
/// when it is clicked.
fn option(ui: &mut Ui, on: bool, mark: Mark, label: &str) -> egui::Response {
    let text = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::proportional(theme::BODY),
        theme::colors().text,
    );
    let size = Vec2::new(OPTION_MARK + OPTION_GAP + text.size().x, 20.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        let kind = match mark {
            Mark::Check => WidgetType::Checkbox,
            Mark::Dot => WidgetType::RadioButton,
        };
        WidgetInfo::selected(kind, ui.is_enabled(), on, label)
    });

    let center = egui::pos2(rect.left() + OPTION_MARK / 2.0, rect.center().y);
    let outline = if response.hovered() || response.has_focus() {
        theme::colors().muted
    } else {
        theme::colors().idle
    };
    let painter = ui.painter();
    match mark {
        Mark::Check => {
            let square = Rect::from_center_size(center, Vec2::splat(OPTION_MARK));
            let radius = CornerRadius::same(3);
            if on {
                painter.rect_filled(square, radius, theme::colors().accent);
                let at = |x: f32, y: f32| square.left_top() + Vec2::new(x, y);
                painter.line(
                    vec![at(3.5, 7.5), at(6.0, 10.0), at(10.5, 4.5)],
                    Stroke::new(1.8, theme::colors().on_accent),
                );
            } else {
                let stroke = Stroke::new(1.5, outline);
                painter.rect(
                    square,
                    radius,
                    theme::colors().field,
                    stroke,
                    StrokeKind::Inside,
                );
            }
        }
        Mark::Dot => {
            let radius = OPTION_MARK / 2.0 - 0.75;
            if on {
                painter.circle_stroke(center, radius, Stroke::new(1.5, theme::colors().accent));
                painter.circle_filled(center, 3.5, theme::colors().accent);
            } else {
                painter.circle(
                    center,
                    radius,
                    theme::colors().field,
                    Stroke::new(1.5, outline),
                );
            }
        }
    }
    let text_at = egui::pos2(
        rect.left() + OPTION_MARK + OPTION_GAP,
        rect.center().y - text.size().y / 2.0,
    );
    painter.galley(text_at, text, theme::colors().text);
    response
}

/// A value shown in the shape of a text field, filling the width left.
fn readout(ui: &mut Ui, text: &str, color: egui::Color32) {
    let size = Vec2::new(ui.available_width(), theme::CONTROL_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(theme::RADIUS),
        theme::colors().field,
        Stroke::new(1.0, theme::colors().border),
        StrokeKind::Inside,
    );
    painter.text(
        rect.left_center() + Vec2::new(8.0, 0.0),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(theme::BODY),
        color,
    );
}

// --- Shared pieces ----------------------------------------------------------

/// The column down the left of the window, with the rooms. It has one id in
/// the lobby and in a room, and so one width.
fn side_panel(ui: &Ui) -> Panel {
    let panel = Panel::left("side").frame(
        Frame::new()
            .fill(theme::colors().panel)
            .inner_margin(Margin::symmetric(16, 14)),
    );
    adjustable(panel, ui, SIDE_WIDTH, SIDE_NARROWEST)
}

/// A column at the side of the window whose inner edge can be dragged, from
/// `narrowest` to what leaves the middle of the window its share. It starts
/// out `width` wide, and the width it is dragged to is remembered.
fn adjustable(panel: Panel, ui: &Ui, width: f32, narrowest: f32) -> Panel {
    let window = ui.ctx().content_rect().width();
    let widest = ((window - MIDDLE_AT_LEAST) / 2.0).max(width);
    panel
        .resizable(true)
        .default_size(width)
        .size_range(narrowest..=widest)
}

/// The frame of a list or a card that opens over the window.
fn popup_frame() -> Frame {
    let colors = theme::colors();
    Frame::new()
        .fill(colors.panel)
        .stroke(Stroke::new(1.0, colors.border))
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin::same(6))
}

/// The name of the app, and beside it the button for its colours.
fn app_name(ui: &mut Ui, settings: &mut Settings) {
    row(ui, theme::CONTROL_HEIGHT, |ui| {
        ui.label(strong("flowerchat").color(theme::colors().muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            palette_picker(ui, settings);
        });
    });
}

/// The button that opens the list of palettes, and the list. A click on a
/// palette changes the colours at once and leaves the list open, so that
/// one after the other can be tried.
fn palette_picker(ui: &mut Ui, settings: &mut Settings) {
    let glyph = RichText::new(icon::PALETTE).size(ICON_SIZE);
    let button = ui
        .add(Button::new(glyph).min_size(Vec2::splat(theme::CONTROL_HEIGHT)))
        .on_hover_text("Colours");
    button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Colours"));
    let chosen = settings.palette();
    // As many as fit in the window, and the rest by scrolling.
    let room = ui.ctx().content_rect().height() - 2.0 * BAR_HEIGHT;
    let height = room.clamp(3.0 * CHOICE_HEIGHT, 12.5 * CHOICE_HEIGHT);
    Popup::menu(&button)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .frame(popup_frame())
        .width(PALETTES_WIDTH)
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ScrollArea::vertical().max_height(height).show(ui, |ui| {
                for palette in &palettes::ALL {
                    if palette_row(ui, palette, palette == chosen).clicked() {
                        settings.palette = palette.id.to_owned();
                    }
                }
            });
        });
}

/// One palette to choose: a taste of its colours, its name, and a mark on
/// the one in use.
fn palette_row(ui: &mut Ui, palette: &Palette, chosen: bool) -> egui::Response {
    const PAD: f32 = 8.0;
    const SWATCH: Vec2 = Vec2::new(38.0, 16.0);
    let colors = theme::colors();
    let size = Vec2::new(ui.available_width(), CHOICE_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, chosen, palette.name));
    let painter = ui.painter();
    if response.hovered() || response.has_focus() {
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::RADIUS),
            colors.control_hover,
        );
    }
    // Its background, with its text, its accent and its warning on it.
    let swatch = Rect::from_min_size(
        egui::pos2(rect.left() + PAD, rect.center().y - SWATCH.y / 2.0),
        SWATCH,
    );
    painter.rect(
        swatch,
        CornerRadius::same(theme::RADIUS),
        palette.colors.background,
        Stroke::new(1.0, colors.border),
        StrokeKind::Inside,
    );
    let dots = [
        palette.colors.text,
        palette.colors.accent,
        palette.colors.warn,
    ];
    for (place, color) in dots.into_iter().enumerate() {
        let x = swatch.left() + SWATCH.x * (place as f32 + 1.0) / 4.0;
        painter.circle_filled(egui::pos2(x, swatch.center().y), 3.0, color);
    }
    painter.text(
        egui::pos2(swatch.right() + PAD, rect.center().y),
        Align2::LEFT_CENTER,
        palette.name,
        FontId::proportional(theme::BODY),
        colors.text,
    );
    if chosen {
        painter.text(
            rect.right_center() - Vec2::new(PAD, 0.0),
            Align2::RIGHT_CENTER,
            icon::CHECK,
            FontId::proportional(ICON_SIZE),
            colors.accent,
        );
    }
    response
}

/// Your own status and controls: what you are sending, mute and deafen,
/// and with `screen` also what you share of your screen.
fn me_block(
    ui: &mut Ui,
    room: &RoomModel,
    env: &Env<'_>,
    state: &mut UiState,
    screen: bool,
    actions: &mut Vec<Action>,
) {
    let me = &room.me;
    row(ui, 20.0, |ui| {
        ui.label(strong(&me.name));
        ui.label(RichText::new("(you)").color(theme::colors().muted));
        if me.muted {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let text = format!("{} Muted", icon::MICROPHONE_SLASH);
                ui.label(strong(text).size(theme::SMALL).color(theme::colors().warn));
            });
        }
    });
    meter(ui, if me.muted { 0.0 } else { me.mic_level });
    ui.add_space(2.0);
    kv(ui, "Sending", kbps(me.sending_kbps));
    kv(ui, "Codec", "Opus, 48 kHz");
    kv(ui, "Mode", mode_text(env, state));
    if screen {
        own_share_figures(ui, room);
    }
    ui.add_space(4.0);

    let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
    let size = Vec2::new(width, BIG_BUTTON_HEIGHT);
    ui.horizontal(|ui| {
        // "Undeafen" plus its icon needs nearly the whole button.
        ui.spacing_mut().button_padding.x = 4.0;
        let (label, glyph) = if me.muted {
            ("Unmute", icon::MICROPHONE_SLASH)
        } else {
            ("Mute", icon::MICROPHONE)
        };
        if ui.add_sized(size, toggle(glyph, label, me.muted)).clicked() {
            actions.push(Action::SetMuted(!me.muted));
        }
        let (label, glyph) = if me.deafened {
            ("Undeafen", icon::SPEAKER_SLASH)
        } else {
            ("Deafen", icon::SPEAKER_HIGH)
        };
        if ui
            .add_sized(size, toggle(glyph, label, me.deafened))
            .clicked()
        {
            actions.push(Action::SetDeafened(!me.deafened));
        }
    });
    if screen {
        share_button(ui, room, env, state, actions);
    }
}

/// What we share of our screen, and with whom.
fn own_share_figures(ui: &mut Ui, room: &RoomModel) {
    kv(ui, "Screen", own_share_text(&room.me.share));
    if let OwnShare::Sharing(sharing) = &room.me.share {
        let video = format!(
            "{} · {}",
            sharing.codec.label(),
            bitrate(Some(f64::from(sharing.kbps)))
        );
        kv(ui, "Video", video);
        kv(
            ui,
            "Encoder",
            engine_text(&sharing.encoder, sharing.software),
        );
        kv(ui, "Encoded in", format!("{:.0} ms", sharing.encode_ms));
        kv(
            ui,
            "Watched by",
            name_list(&room.my_watchers(), "Nobody yet"),
        );
    }
}

/// The heights a shared screen can be limited to. `None` sends it at the
/// size it has.
const SHARE_HEIGHTS: [Option<u32>; 5] = [None, Some(2160), Some(1440), Some(1080), Some(720)];
const SHARE_RATES: [u32; 2] = [30, 60];
/// The bitrates a shared screen can be held to, in Mbit/s.
const SHARE_MBPS: [u32; 12] = [1, 2, 3, 4, 6, 8, 10, 15, 20, 30, 40, 50];

/// One setting of a share: what it is on the left, and on the right the
/// box to choose in. Gives what the box itself answers to.
fn share_setting(
    ui: &mut Ui,
    name: &str,
    chosen: String,
    choices: impl FnOnce(&mut Ui),
) -> egui::Response {
    let mut shown = None;
    row(ui, theme::CONTROL_HEIGHT, |ui| {
        ui.label(muted(name));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let picker = ComboBox::from_id_salt(("share", name))
                .width(SHARE_BOX_WIDTH)
                .selected_text(chosen)
                .truncate()
                .show_ui(ui, choices);
            shown = Some(picker.response);
        });
    });
    shown.expect("the row was drawn")
}

/// The resolution, frame rate, bitrate and codec to share a screen at, the
/// last from among `codecs`, and whether its sound goes with it. All can
/// be changed while sharing.
fn share_settings(ui: &mut Ui, room: &RoomModel, settings: &mut Settings, codecs: &[ShareCodec]) {
    ui.spacing_mut().item_spacing.y = 4.0;
    let source = match &room.me.share {
        OwnShare::Sharing(sharing) => Some((sharing.source_width, sharing.source_height)),
        _ => None,
    };
    // A screen smaller than the resolution chosen is sent as it is.
    let height_label = |choice: Option<u32>| match (choice, source) {
        (None, Some((width, height))) => format!("Native ({})", resolution(width, height)),
        (None, None) => "Native".to_owned(),
        (Some(height), _) => format!("{height}p"),
    };
    share_setting(
        ui,
        "Resolution",
        height_label(settings.share_height),
        |ui| {
            for choice in SHARE_HEIGHTS {
                let chosen = settings.share_height == choice;
                if ui.selectable_label(chosen, height_label(choice)).clicked() {
                    settings.share_height = choice;
                }
            }
        },
    );
    let rate_label = |fps: u32| format!("{fps} fps");
    share_setting(ui, "Frame rate", rate_label(settings.share_fps), |ui| {
        for fps in SHARE_RATES {
            let chosen = settings.share_fps == fps;
            if ui.selectable_label(chosen, rate_label(fps)).clicked() {
                settings.share_fps = fps;
            }
        }
    });
    // Left to itself, the bitrate follows the size and frame rate. What it
    // comes to is among the figures of the share.
    let bitrate_label = |kbps: Option<u32>| match kbps {
        None => "Automatic".to_owned(),
        Some(kbps) if kbps % 1000 == 0 => format!("{} Mbps", kbps / 1000),
        Some(kbps) => bitrate(Some(f64::from(kbps))),
    };
    share_setting(ui, "Bitrate", bitrate_label(settings.share_kbps), |ui| {
        let choices = SHARE_MBPS.map(|mbps| Some(mbps * 1000));
        for choice in [None].into_iter().chain(choices) {
            let chosen = settings.share_kbps == choice;
            if ui.selectable_label(chosen, bitrate_label(choice)).clicked() {
                settings.share_kbps = choice;
            }
        }
    });

    // A codec chosen on another machine may not be one this one has.
    let mut codec = settings.share_codec();
    if !codecs.iter().any(|choice| choice.codec == codec)
        && let Some(first) = codecs.first()
    {
        codec = first.codec;
        settings.share_codec = codec.id().into();
    }
    // The list says what would encode each codec, and the box says so when
    // pointed at.
    let picker = share_setting(ui, "Codec", codec.label().to_owned(), |ui| {
        for choice in codecs {
            let chosen = codec == choice.codec;
            let text = format!(
                "{} · {}",
                choice.codec.label(),
                engine_text(choice.encoder, choice.software)
            );
            if ui.selectable_label(chosen, text).clicked() {
                settings.share_codec = choice.codec.id().into();
            }
        }
    });
    if let Some(choice) = codecs.iter().find(|choice| choice.codec == codec) {
        let hint = if choice.software {
            format!(
                "{} is encoded by {} on the processor here, for want of a graphics \
                 card that flowerchat can use for it. That takes longer, and may not \
                 keep up with a large picture.",
                codec.label(),
                choice.encoder
            )
        } else {
            format!(
                "{} is encoded by {} on the graphics card.",
                codec.label(),
                choice.encoder
            )
        };
        picker.on_hover_text(hint);
    }
    // What the machine plays, with the call itself left out.
    if option(ui, settings.share_sound, Mark::Check, "With sound").clicked() {
        settings.share_sound = !settings.share_sound;
    }
}

/// Starts and stops sharing our own screen, across the width available.
///
/// How it is shared is set in the panel that asks what to share. While
/// sharing there is no such panel, and where the desktop does the asking
/// there never is one, so then a button beside this one opens the settings.
fn share_button(
    ui: &mut Ui,
    room: &RoomModel,
    env: &Env<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
) {
    let share = &room.me.share;
    let settings_beside = match share {
        OwnShare::NotSharing => env.desktop_asks,
        OwnShare::Starting => false,
        OwnShare::Sharing(_) => true,
    };
    state.share_settings_open &= settings_beside;
    row(ui, BIG_BUTTON_HEIGHT, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let mut size = Vec2::new(ui.available_width(), BIG_BUTTON_HEIGHT);
        if settings_beside {
            size.x -= BIG_BUTTON_HEIGHT + ui.spacing().item_spacing.x;
        }
        match share {
            OwnShare::NotSharing => {
                let button = toggle(icon::MONITOR, "Share screen", false);
                if ui.add_sized(size, button).clicked() {
                    actions.push(Action::ShareScreen);
                }
            }
            OwnShare::Starting => {
                let button = toggle(icon::MONITOR, "Choosing a screen…", false);
                ui.add_enabled(false, |ui: &mut Ui| ui.add_sized(size, button));
            }
            OwnShare::Sharing(_) => {
                let button = toggle(icon::MONITOR, "Stop sharing", true);
                if ui.add_sized(size, button).clicked() {
                    actions.push(Action::StopSharing);
                }
            }
        }
        if settings_beside {
            share_settings_button(ui, room, env, state);
        }
    });
}

/// The button that opens the settings of a share in a card, and the card.
/// It stays open while they are tried, with the figures of the share in
/// sight beside it.
fn share_settings_button(ui: &mut Ui, room: &RoomModel, env: &Env<'_>, state: &mut UiState) {
    const LABEL: &str = "Sharing settings";
    // From the font of the icons alone: the text font has a letter of its
    // own in this place.
    let glyph = RichText::new(icon::GEAR_SIX).font(FontId::new(ICON_SIZE, theme::icons()));
    ui.spacing_mut().button_padding.x = 4.0;
    let button = ui
        .add_sized(Vec2::splat(BIG_BUTTON_HEIGHT), Button::new(glyph))
        .on_hover_text(LABEL);
    button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, LABEL));
    if button.clicked() {
        state.share_settings_open = !state.share_settings_open;
    }
    // The lists of the boxes open over the card and count as outside of
    // it. egui remembers one open list or card at a time, so whether this
    // one is open is ours to remember, and to end.
    let list_open = Popup::is_any_open(ui.ctx());
    let settings = &mut state.settings;
    let card = Popup::from_response(&button)
        .open_bool(&mut state.share_settings_open)
        .close_behavior(PopupCloseBehavior::IgnoreClicks)
        .align(egui::RectAlign::RIGHT_END)
        .gap(8.0)
        .frame(popup_frame().inner_margin(Margin::symmetric(12, 10)))
        .width(SHARE_SETTINGS_WIDTH)
        .show(|ui| {
            ui.set_width(SHARE_SETTINGS_WIDTH);
            ui.label(strong(LABEL));
            ui.add_space(4.0);
            share_settings(ui, room, settings, env.codecs);
        });
    let left = card.is_some_and(|card| card.response.clicked_elsewhere());
    if left && !list_open && !button.clicked() {
        state.share_settings_open = false;
    }
}

/// Asks which screen or window to share, over the rest of the window.
/// Its settings are under what there is to choose from.
fn share_picker(
    ui: &mut Ui,
    room: &RoomModel,
    choices: &Choices,
    env: &Env<'_>,
    settings: &mut Settings,
    actions: &mut Vec<Action>,
) {
    let window = ui.ctx().content_rect();
    let width = (window.width() - 48.0).min(PICKER_WIDTH);
    // Everything but the list of windows has a fixed height.
    let fixed = 340.0 + CHOICE_HEIGHT * choices.screens.len() as f32;
    let room_for_windows = (window.height() - fixed).max(CHOICE_HEIGHT * 3.0);
    let frame = Frame::new()
        .fill(theme::colors().panel)
        .stroke(Stroke::new(1.0, theme::colors().border))
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin::symmetric(16, 14));
    let modal = egui::Modal::new(egui::Id::new("share-picker"))
        .frame(frame)
        .show(ui.ctx(), |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 2.0;
            row(ui, theme::CONTROL_HEIGHT, |ui| {
                ui.label(strong("Share screen"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        actions.push(Action::ShareNothing);
                    }
                });
            });
            ui.add_space(6.0);
            ui.label(muted("Screens"));
            for choice in &choices.screens {
                if choice_row(ui, icon::MONITOR, choice).clicked() {
                    actions.push(Action::Share(Picked::Screen(choice.id)));
                }
            }
            ui.add_space(8.0);
            ui.label(muted("Windows"));
            if choices.windows.is_empty() {
                ui.label(muted("No window is open."));
            }
            ScrollArea::vertical()
                .max_height(room_for_windows)
                .show(ui, |ui| {
                    for choice in &choices.windows {
                        if choice_row(ui, icon::APP_WINDOW, choice).clicked() {
                            actions.push(Action::Share(Picked::Window(choice.id)));
                        }
                    }
                });
            ui.add_space(8.0);
            ui.label(muted("Settings"));
            share_settings(ui, room, settings, env.codecs);
        });
    // Escape, or a click beside the panel.
    if modal.should_close() {
        actions.push(Action::ShareNothing);
    }
}

/// One thing that could be shared: what it is on the left, and on the
/// right its size or the program it belongs to.
fn choice_row(ui: &mut Ui, glyph: &str, choice: &Choice) -> egui::Response {
    const PAD: f32 = 8.0;
    let size = Vec2::new(ui.available_width(), CHOICE_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &choice.title));
    let painter = ui.painter();
    if response.hovered() || response.has_focus() {
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::RADIUS),
            theme::colors().control_hover,
        );
    }
    // A line of text cut short with "…" where it would pass `width`.
    let line = |text: &str, size: f32, color: egui::Color32, width: f32| {
        let mut job =
            LayoutJob::simple_singleline(text.to_owned(), FontId::proportional(size), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
        painter.layout_job(job)
    };
    painter.text(
        rect.left_center() + Vec2::new(PAD, 0.0),
        Align2::LEFT_CENTER,
        glyph,
        FontId::proportional(ICON_SIZE),
        theme::colors().muted,
    );
    let inner = rect.width() - 2.0 * PAD - ICON_SIZE - 8.0;
    let detail = line(
        &choice.detail,
        theme::SMALL,
        theme::colors().muted,
        inner * 0.4,
    );
    let title = line(
        &choice.title,
        theme::BODY,
        theme::colors().text,
        inner - detail.size().x - 12.0,
    );
    let title_at = egui::pos2(
        rect.left() + PAD + ICON_SIZE + 8.0,
        rect.center().y - title.size().y / 2.0,
    );
    let detail_at = egui::pos2(
        rect.right() - PAD - detail.size().x,
        rect.center().y - detail.size().y / 2.0,
    );
    painter.galley(title_at, title, theme::colors().text);
    painter.galley(detail_at, detail, theme::colors().muted);
    response
}

/// The small button that opens someone's shared screen.
fn watch_button(ui: &mut Ui, peer: &PeerRow) -> egui::Response {
    let text = strong("Watch")
        .size(theme::SMALL)
        .color(theme::colors().on_accent);
    let button = Button::new(text)
        .fill(theme::colors().accent)
        .min_size(Vec2::new(0.0, 24.0));
    let response = ui.add(button);
    response.widget_info(|| {
        let label = format!("Watch {}'s screen", peer.name);
        WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label)
    });
    response
}

/// A button that turns orange while the state it controls is on.
fn toggle<'a>(glyph: &str, label: &str, on: bool) -> Button<'a> {
    if on {
        Button::new(icon_label(glyph, label, theme::colors().on_warn, true))
            .fill(theme::colors().warn)
    } else {
        Button::new(icon_label(glyph, label, theme::colors().text, false))
    }
}

/// An icon followed by a label. The icon is drawn larger than the text,
/// because the glyphs are hard to tell apart at body size.
fn icon_label(glyph: &str, label: &str, color: egui::Color32, heavy: bool) -> LayoutJob {
    let format = |font_id| TextFormat {
        font_id,
        color,
        valign: Align::Center,
        ..Default::default()
    };
    let family = if heavy {
        theme::semibold()
    } else {
        egui::FontFamily::Proportional
    };
    let mut job = LayoutJob::default();
    job.append(glyph, 0.0, format(FontId::proportional(ICON_SIZE)));
    job.append(label, 5.0, format(FontId::new(theme::BODY, family)));
    job
}

/// The timeline and the message field. `titled` adds a heading, for layouts
/// where nothing else says that this is the chat.
fn chat(
    ui: &mut Ui,
    room: &RoomModel,
    env: &Env<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
    titled: bool,
) {
    // The field takes the height its text needs, at the bottom, and the
    // messages get what is left above it. Each is given its place outright.
    CentralPanel::no_frame().show(ui, |ui| {
        let whole = ui.available_rect_before_wrap();
        let height = draft_height(ui);
        let (above, below) = whole.split_top_bottom_at_y(whole.bottom() - height);
        let above = above.with_max_y(above.max.y - 8.0);
        // Neither is let to ask for more: what they are in may be a
        // column whose width is the user's to set, and it would take a
        // wish for more room as a reason to grow.
        ui.allocate_rect(whole, Sense::hover());
        composer(ui, below, room, env, state, actions);
        let mut messages = ui.new_child(egui::UiBuilder::new().max_rect(above));
        messages.shrink_clip_rect(above);
        {
            let ui = &mut messages;
            if titled {
                ui.label(strong("Chat"));
                ui.add_space(4.0);
            }
            let shown = ScrollArea::vertical()
                .id_salt("timeline")
                .auto_shrink(false)
                .stick_to_bottom(true)
                .animated(false)
                .show(ui, |ui| {
                    timeline_rows(ui, room, env, actions);
                    if state.chat_to_end {
                        ui.scroll_to_cursor(Some(Align::BOTTOM));
                    }
                });
            // What came in since the end was last in sight is new.
            let end = shown.content_size.y - shown.inner_rect.height();
            if shown.state.offset.y >= end - NEAR_THE_END {
                state.messages_seen = message_count(room);
                state.chat_to_end = false;
            }
            let new = unread(room, state);
            if new > 0 && new_messages_button(ui, shown.inner_rect, new).clicked() {
                state.chat_to_end = true;
            }
        }
    });
}

/// How far from its end the chat still counts as being there.
const NEAR_THE_END: f32 = 8.0;
/// Between messages, and between those under one heading.
const BETWEEN_MESSAGES: f32 = 8.0;
const UNDER_ONE_HEADING: f32 = 3.0;

/// The messages and what happened in the room, from the oldest down.
fn timeline_rows(ui: &mut Ui, room: &RoomModel, env: &Env<'_>, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    for (place, row) in timeline::rows(&room.timeline) {
        if place > 0 {
            let goes_on = matches!(row, Row::Entry { heading: false, .. });
            ui.add_space(if goes_on {
                UNDER_ONE_HEADING
            } else {
                BETWEEN_MESSAGES
            });
        }
        ui.push_id(place, |ui| match row {
            Row::Happened { time, text } => {
                ui.label(muted(format!("{time} · {text}")));
            }
            Row::Entry { entry, heading } => timeline_entry(ui, entry, heading, env, actions),
        });
    }
}

/// The button that goes to the end of the chat, over the bottom of the
/// messages in `within`, for when `new` ones came in below what is read.
fn new_messages_button(ui: &mut Ui, within: Rect, new: usize) -> egui::Response {
    let colors = theme::colors();
    let format = |font_id| TextFormat {
        font_id,
        color: colors.on_accent,
        valign: Align::Center,
        ..Default::default()
    };
    let mut label = LayoutJob::default();
    let words = FontId::new(theme::SMALL, theme::semibold());
    label.append(&format!("{new} new"), 0.0, format(words));
    let arrow = FontId::new(theme::BODY, theme::icons());
    label.append(icon::ARROW_DOWN, 5.0, format(arrow));
    let text = ui.painter().layout_job(label);
    let size = Vec2::new(text.size().x + 24.0, 26.0);
    let center = within.center_bottom() - Vec2::new(0.0, size.y / 2.0 + 6.0);
    let spot = Rect::from_center_size(center, size);
    let button = ui.interact(spot, ui.id().with("new-messages"), Sense::click());
    button.widget_info(|| {
        let label = format!("Go to {new} new messages");
        WidgetInfo::labeled(WidgetType::Button, true, label)
    });
    let radius = CornerRadius::same((size.y / 2.0) as u8);
    let painter = ui.painter();
    painter.rect_filled(spot, radius, colors.accent);
    if button.hovered() || button.has_focus() {
        let ring = Stroke::new(1.5, colors.on_accent);
        painter.rect_stroke(spot.shrink(1.0), radius, ring, StrokeKind::Inside);
    }
    painter.galley(spot.center() - text.size() / 2.0, text, colors.on_accent);
    button.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// What the field for writing a message is known by.
fn draft_id() -> egui::Id {
    egui::Id::new("chat-draft")
}

/// How tall the field for writing a message is: as tall as its text was
/// the last time it was drawn, from one line up to a few. The field has to
/// be given its place before its text is laid out.
fn draft_height(ui: &Ui) -> f32 {
    ui.data(|data| data.get_temp::<f32>(draft_id().with("height")))
        .unwrap_or(theme::CONTROL_HEIGHT)
        .clamp(theme::CONTROL_HEIGHT, DRAFT_HEIGHT)
}

/// Where a message is written, in `within`: the button that attaches files,
/// the one that shows how to write, the field, which grows with what is
/// typed into it, and the button that sends. Enter sends too, and Shift
/// with Enter starts a new line.
fn composer(
    ui: &mut Ui,
    within: Rect,
    room: &RoomModel,
    env: &Env<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
) {
    const GAP: f32 = 6.0;
    const SEND_WIDTH: f32 = 54.0;
    let id = draft_id();
    let typing = ui.memory(|memory| memory.has_focus(id));
    let shift = ui.input(|input| input.modifiers.shift);
    // Taken before the field sees it, which would make a new line of it.
    let entered = typing
        && !shift
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));

    // The buttons stay at the bottom while the field grows.
    let beside = |left: f32, width: f32| {
        Rect::from_min_max(
            egui::pos2(left, within.bottom() - theme::CONTROL_HEIGHT),
            egui::pos2(left + width, within.bottom()),
        )
    };
    let glyph = |glyph: &str| {
        let button = Button::new(RichText::new(glyph).size(ICON_SIZE));
        button.min_size(Vec2::splat(theme::CONTROL_HEIGHT))
    };
    {
        let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(within));
        ui.spacing_mut().button_padding.x = 4.0;
        let mut left = within.left();
        let attach = ui
            .put(beside(left, theme::CONTROL_HEIGHT), glyph(icon::PAPERCLIP))
            .on_hover_text("Share files with the room. They can be dropped on the window too.");
        attach.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Attach files"));
        if attach.clicked() {
            actions.push(Action::AttachFiles);
        }
        left += theme::CONTROL_HEIGHT + GAP;
        let help = ui
            .put(beside(left, theme::CONTROL_HEIGHT), glyph(icon::QUESTION))
            .on_hover_text(WRITING);
        help.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, WRITING));
        how_to_write(&help, env);
    }
    let before = 2.0 * (theme::CONTROL_HEIGHT + GAP);
    let send_at = beside(within.right() - SEND_WIDTH, SEND_WIDTH);
    let field_at = Rect::from_min_max(
        within.left_top() + Vec2::new(before, 0.0),
        egui::pos2(send_at.left() - GAP, within.bottom()),
    );
    let mut field = ui.new_child(egui::UiBuilder::new().max_rect(field_at));
    field.shrink_clip_rect(field_at);
    let height = within.height();
    let written = ScrollArea::vertical()
        .id_salt("draft")
        .max_height(height)
        .show(&mut field, |ui| {
            ui.add(
                TextEdit::multiline(&mut state.chat_draft)
                    .id(id)
                    .hint_text(format!("Message {}", room.room))
                    .desired_rows(1)
                    .desired_width(f32::INFINITY)
                    .min_size(Vec2::new(0.0, theme::CONTROL_HEIGHT))
                    .margin(Margin::symmetric(8, 5)),
            );
        });
    let wanted = written
        .content_size
        .y
        .clamp(theme::CONTROL_HEIGHT, DRAFT_HEIGHT);
    if (wanted - height).abs() > 0.5 {
        ui.data_mut(|data| data.insert_temp(id.with("height"), wanted));
        ui.ctx().request_repaint();
    }
    let send = ui.put(send_at, Button::new("Send")).clicked();
    let text = state.chat_draft.trim();
    if (send || entered) && !text.is_empty() {
        actions.push(Action::SendChat(text.to_owned()));
        state.chat_draft.clear();
        // To what was just written, also from further up.
        state.chat_to_end = true;
        ui.memory_mut(|memory| memory.request_focus(id));
    }
}

/// What the card that shows how to write is called.
const WRITING: &str = "Formatting";

/// The card that shows how a message is written: on the left what to type,
/// and on the right what becomes of it, drawn as the chat draws it.
fn how_to_write(button: &egui::Response, env: &Env<'_>) {
    const EXAMPLES: [&str; 7] = [
        "**bold** *italic* ~~struck~~",
        "`code`",
        "```python\nprint(\"hi\")\n```",
        "> a quote",
        "- a list",
        "LaTeX: $\\frac{a}{b}$",
        "Typst: $a/b$",
    ];
    // A card stretches its lines to its width, which text is not to be.
    let plain = |ui: &mut Ui, text: RichText| {
        ui.with_layout(Layout::top_down(Align::Min), |ui| ui.label(text));
    };
    let window = button.ctx.content_rect().width();
    let width = WRITING_WIDTH.min(window - 48.0);
    Popup::menu(button)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .align(egui::RectAlign::TOP_START)
        .gap(8.0)
        .frame(popup_frame().inner_margin(Margin::symmetric(12, 10)))
        .width(width)
        .show(|ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(strong(WRITING));
            for (place, example) in EXAMPLES.iter().enumerate() {
                ui.push_id(place, |ui| {
                    ui.columns(2, |columns| {
                        let typed = RichText::new(*example)
                            .monospace()
                            .size(theme::SMALL)
                            .color(theme::colors().muted);
                        plain(&mut columns[0], typed);
                        markdown::draw(&mut columns[1], example, env.thumbs);
                    });
                });
            }
            let more = "$$ at both ends puts a formula on a line of its own. \
                        Shift+Enter starts a new line.";
            plain(ui, muted(more));
        });
}

/// Says, over the whole window, what dropping the files held over it does.
fn drop_hint(ui: &Ui, room: &str) {
    let colors = theme::colors();
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop-hint"));
    let painter = ui.ctx().layer_painter(layer);
    let window = ui.ctx().content_rect();
    painter.rect_filled(
        window,
        CornerRadius::ZERO,
        colors.background.gamma_multiply(0.9),
    );
    painter.rect_stroke(
        window.shrink(12.0),
        CornerRadius::same(theme::RADIUS * 2),
        Stroke::new(2.0, colors.accent),
        StrokeKind::Inside,
    );
    painter.text(
        window.center(),
        Align2::CENTER_CENTER,
        format!("Drop to share with {room}"),
        FontId::new(theme::TITLE, theme::semibold()),
        colors.text,
    );
}

/// One message, file or notice. Without a `heading` it goes on under the
/// one before it.
fn timeline_entry(
    ui: &mut Ui,
    entry: &Entry,
    heading: bool,
    env: &Env<'_>,
    actions: &mut Vec<Action>,
) {
    let head = |ui: &mut Ui, from: &str| {
        if !heading {
            return;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(strong(from));
            ui.label(
                RichText::new(&entry.time)
                    .size(theme::TINY)
                    .color(theme::colors().muted),
            );
        });
    };
    match &entry.kind {
        // Told in rows of their own.
        EntryKind::Event(_) => {}
        EntryKind::Notice(text) => {
            ui.label(muted(format!("{} · {text}", entry.time)));
        }
        EntryKind::Message { from, text, .. } => {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                head(ui, from);
                markdown::draw(ui, text, env.thumbs);
            });
        }
        EntryKind::File { from, file } => {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                head(ui, from);
                shared_file(ui, file, env, actions);
            });
        }
    }
}

/// A file someone shares: the picture itself if it is one and it is here,
/// and a card with its name, how far it has come and what can be done
/// with it.
fn shared_file(ui: &mut Ui, file: &SharedFile, env: &Env<'_>, actions: &mut Vec<Action>) {
    let colors = theme::colors();
    let shown = file.path().filter(|_| file.is_picture());
    if let Some(path) = shown
        && let Some(Thumb::Ready(picture)) = env.thumbs.get(path)
    {
        let size = picture.size_vec2();
        let most = Vec2::new(
            ui.available_width().min(PICTURE_AT_MOST.x),
            PICTURE_AT_MOST.y,
        );
        let scale = (most.x / size.x).min(most.y / size.y).min(1.0);
        let image = egui::Image::new((picture.id(), size * scale))
            .corner_radius(CornerRadius::same(theme::RADIUS))
            .sense(Sense::click());
        let response = ui
            .add(image)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            let label = format!("Open {}", file.name);
            WidgetInfo::labeled(WidgetType::Button, true, label)
        });
        if response.clicked() {
            actions.push(Action::OpenFile(path.to_owned()));
        }
    }

    let size = file_size(file.size);
    let (detail, problem) = match &file.state {
        FileState::Offered => (size, false),
        FileState::Fetching { received } => (format!("{} of {size}", file_size(*received)), false),
        FileState::Here { kept: false, .. } => (size, false),
        FileState::Here { kept: true, .. } if file.owner.is_none() => {
            (format!("{size} · shared from this computer"), false)
        }
        FileState::Here { kept: true, .. } => (format!("{size} · downloaded"), false),
        FileState::Failed(reason) => (format!("Could not be fetched: {reason}"), true),
        FileState::Gone => ("Whoever shared it left before it was fetched".into(), true),
    };
    Frame::new()
        .fill(colors.control)
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width((ui.available_width().min(FILE_WIDTH) - 20.0).max(0.0));
            ui.spacing_mut().item_spacing.y = 4.0;
            row(ui, 36.0, |ui| {
                let glyph = if file.is_picture() {
                    icon::IMAGE
                } else {
                    icon::FILE
                };
                let (spot, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                ui.painter().text(
                    spot.center(),
                    Align2::CENTER_CENTER,
                    glyph,
                    FontId::new(22.0, theme::icons()),
                    colors.muted,
                );
                // The button is placed first, from the right, so that it
                // is the name that gives way when space runs out.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    file_button(ui, file, actions);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add_space(2.0);
                        ui.add(egui::Label::new(strong(&file.name)).truncate());
                        let detail = if problem {
                            muted(detail).color(colors.warn)
                        } else {
                            muted(detail)
                        };
                        ui.add(egui::Label::new(detail).truncate());
                    });
                });
            });
            if let FileState::Fetching { received } = file.state {
                meter(ui, received as f32 / file.size.max(1) as f32);
            }
        });
}

/// What can be done with a shared file as it stands, if anything.
fn file_button(ui: &mut Ui, file: &SharedFile, actions: &mut Vec<Action>) {
    let label = |ui: &mut Ui, text: &str| {
        let button = ui.button(text);
        button.widget_info(|| {
            let label = format!("{text} {}", file.name);
            WidgetInfo::labeled(WidgetType::Button, true, label)
        });
        button.clicked()
    };
    let id = file.id;
    let offer = match (&file.state, file.owner) {
        (FileState::Offered, Some(from)) => Some(("Download", Action::FetchFile { from, id })),
        (FileState::Failed(_), Some(from)) => Some(("Try again", Action::FetchFile { from, id })),
        (FileState::Here { kept: false, .. }, Some(from)) => {
            Some(("Save", Action::KeepFile { from, id }))
        }
        (FileState::Here { path, kept: true }, _) => {
            Some(("Show in folder", Action::RevealFile(path.clone())))
        }
        _ => None,
    };
    if let Some((text, action)) = offer
        && label(ui, text)
    {
        actions.push(action);
    }
}

/// Speaking indicator: a ringed dot while speaking, a hollow one otherwise.
fn indicator(ui: &mut Ui, peer: &PeerRow) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    let center = rect.center();
    let painter = ui.painter();
    if !peer.connected() {
        painter.circle_stroke(center, 3.5, Stroke::new(1.5, theme::colors().border));
    } else if peer.muted {
        painter.text(
            center,
            Align2::CENTER_CENTER,
            icon::MICROPHONE_SLASH,
            FontId::proportional(14.0),
            theme::colors().warn,
        );
    } else if peer.speaking {
        painter.circle_filled(center, 3.5, theme::colors().accent);
        painter.circle_stroke(center, 6.5, Stroke::new(1.5, theme::colors().accent));
    } else {
        painter.circle_stroke(center, 3.5, Stroke::new(1.5, theme::colors().idle));
    }
}

fn meter(ui: &mut Ui, level: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
    let radius = CornerRadius::same(3);
    ui.painter()
        .rect_filled(rect, radius, theme::colors().border);
    if level > 0.0 {
        let mut filled = rect;
        filled.set_width(rect.width() * level.clamp(0.0, 1.0));
        ui.painter()
            .rect_filled(filled, radius, theme::colors().accent);
    }
}

/// How loud someone is played, for layouts that place widgets from the
/// right: the percentage, and the slider left of it.
fn volume_rtl(ui: &mut Ui, peer: &PeerRow, width: f32, actions: &mut Vec<Action>) {
    if !peer.connected() {
        return;
    }
    ui.add_sized([34.0, 16.0], egui::Label::new(muted(volume_text(peer))));
    volume_slider(ui, peer, width, actions);
}

fn volume_slider(ui: &mut Ui, peer: &PeerRow, width: f32, actions: &mut Vec<Action>) {
    let mut volume = peer.volume;
    ui.spacing_mut().slider_width = width;
    // The handle's size follows this height.
    ui.spacing_mut().interact_size.y = 18.0;
    let slider = egui::Slider::new(&mut volume, 0.0..=2.0).show_value(false);
    if ui.add(slider).changed() {
        actions.push(Action::SetPeerVolume {
            id: peer.id,
            volume,
        });
    }
}

fn volume_text(peer: &PeerRow) -> String {
    format!("{:.0}%", peer.volume * 100.0)
}

/// A label on the left and its value on the right.
fn kv(ui: &mut Ui, key: &str, value: impl Into<String>) {
    row(ui, 18.0, |ui| {
        ui.label(muted(key));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(value).size(theme::SMALL)).truncate());
        });
    });
}

/// A full-width horizontal strip of a fixed height, vertically centred.
fn row(ui: &mut Ui, height: f32, contents: impl FnOnce(&mut Ui)) {
    let size = Vec2::new(ui.available_width(), height);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), contents);
}

// --- Wording ----------------------------------------------------------------

/// How the microphone is being sent, for the block about yourself.
fn mode_text(env: &Env<'_>, state: &UiState) -> &'static str {
    match state.settings.send {
        SendMode::Always => "Open mic",
        SendMode::WhileKeyHeld if env.transmitting => "Key held, sending",
        SendMode::WhileKeyHeld => "Hold key to talk",
    }
}

fn peer_name(peer: &PeerRow) -> RichText {
    if peer.connected() {
        strong(&peer.name)
    } else {
        RichText::new(&peer.name).color(theme::colors().muted)
    }
}

fn status(peer: &PeerRow) -> RichText {
    let (text, color) = match peer.state {
        ConnectionState::Connecting => ("Connecting…", theme::colors().muted),
        ConnectionState::Disconnected => ("Connection lost", theme::colors().warn),
        ConnectionState::Failed => ("Unreachable", theme::colors().warn),
        ConnectionState::Closed => ("Closed", theme::colors().muted),
        ConnectionState::Connected if peer.muted => ("Muted", theme::colors().warn),
        ConnectionState::Connected if peer.speaking => ("Speaking", theme::colors().text),
        ConnectionState::Connected => ("Idle", theme::colors().muted),
    };
    RichText::new(text).color(color)
}

fn route(peer: &PeerRow) -> String {
    match peer.stats.route {
        Some(Route::Direct) => "Direct".into(),
        Some(Route::Relayed) => "Relayed".into(),
        None => "–".into(),
    }
}

/// One line with what the table's columns would show, for narrow windows.
fn summary_line(peer: &PeerRow) -> String {
    if !peer.connected() {
        return status(peer).text().to_owned();
    }
    let stats = &peer.stats;
    [
        status(peer).text().to_owned(),
        route(peer).to_lowercase(),
        millis(stats.round_trip_ms),
        percent(stats.loss_percent),
    ]
    .into_iter()
    .filter(|part| part != "–")
    .collect::<Vec<_>>()
    .join(" · ")
}

fn headcount(room: &RoomModel) -> String {
    let total = room.peers.len() + 1;
    let connected = room.connected_count();
    let people = match room.peers.len() {
        0 => return "Only you so far".into(),
        others if others == connected => format!("{total} in the room"),
        others => format!("{total} in the room, {connected} of {others} connected"),
    };
    match room.sharing_count() {
        0 => people,
        sharing => format!("{people}, {sharing} sharing a screen"),
    }
}

fn message_count(room: &RoomModel) -> usize {
    room.timeline
        .iter()
        .filter(|entry| {
            matches!(
                entry.kind,
                EntryKind::Message { .. } | EntryKind::File { .. }
            )
        })
        .count()
}

/// How many chat messages have arrived since the end of the chat was last
/// on screen.
fn unread(room: &RoomModel, state: &UiState) -> usize {
    message_count(room).saturating_sub(state.messages_seen)
}

/// What encodes or decodes, by name, and whether that is the graphics
/// card (hardware) or a library on the processor (software).
fn engine_text(name: &str, software: bool) -> String {
    let kind = if software { "software" } else { "hardware" };
    format!("{name} ({kind})")
}

fn own_share_text(share: &OwnShare) -> String {
    match share {
        OwnShare::NotSharing => "Not sharing".into(),
        OwnShare::Starting => "Starting…".into(),
        OwnShare::Sharing(sharing) => format!(
            "{} · {} fps",
            resolution(sharing.width, sharing.height),
            sharing.fps
        ),
    }
}

/// Names in a row, or `nobody` when there are none.
fn name_list(names: &[String], nobody: &str) -> String {
    if names.is_empty() {
        nobody.to_owned()
    } else {
        names.join(", ")
    }
}

fn resolution(width: u32, height: u32) -> String {
    if width == 0 {
        "–".into()
    } else {
        format!("{width} × {height}")
    }
}

/// A video bitrate, in the unit that suits its size.
fn bitrate(kbps: Option<f64>) -> String {
    match kbps {
        Some(kbps) if kbps >= 1000.0 => format!("{:.1} Mbps", kbps / 1000.0),
        Some(kbps) => format!("{kbps:.0} kbps"),
        None => "–".into(),
    }
}

/// What the interface shows about a screen being watched.
struct StreamFigures {
    resolution: String,
    frame_rate: String,
    codec: String,
    /// What decodes it here, and whether that is the graphics card.
    decoder: String,
    bitrate: String,
    delay: String,
    frames_dropped: String,
    packets_lost: String,
    route: String,
    /// Whether sound comes with the picture, and its bitrate.
    sound: bool,
    sound_bitrate: String,
}

impl StreamFigures {
    fn of(room: &RoomModel, watching: &Watching, state: &UiState) -> Self {
        let stats = &watching.stats;
        let peer = room.peer(watching.id);
        let started = stats.width > 0;
        // From the screen being captured to the frame being ready to show:
        // encoding, half a round trip, the receive buffer and decoding.
        // What the capture itself and the display add is not known.
        let delay = peer.filter(|_| started).and_then(|peer| {
            let sharing = peer.sharing.as_ref()?;
            let network = peer.stats.round_trip_ms? / 2.0;
            let buffer = f64::from(state.settings.receive_buffer_ms);
            Some(sharing.encode_ms + network + buffer + stats.decode_ms)
        });
        Self {
            resolution: resolution(stats.width, stats.height),
            frame_rate: if started {
                format!("{:.0} fps", stats.fps)
            } else {
                "–".into()
            },
            codec: match peer.and_then(|peer| peer.sharing.as_ref()) {
                Some(sharing) => sharing.codec.label().into(),
                None => "–".into(),
            },
            decoder: if started {
                engine_text(stats.decoder, stats.software)
            } else {
                "–".into()
            },
            bitrate: bitrate(peer.and_then(|peer| peer.stats.video_receiving_kbps)),
            delay: millis(delay),
            frames_dropped: percent(started.then_some(stats.dropped_percent)),
            packets_lost: percent(peer.and_then(|peer| peer.stats.video_loss_percent)),
            route: peer.map_or_else(|| "–".into(), route),
            sound: peer
                .and_then(|peer| peer.sharing.as_ref())
                .is_some_and(|sharing| sharing.sound),
            sound_bitrate: kbps(peer.and_then(|peer| peer.stats.sound_receiving_kbps)),
        }
    }
}

/// The size of a file, in the unit that suits it.
fn file_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["kB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return match bytes {
            1 => "1 byte".into(),
            bytes => format!("{bytes} bytes"),
        };
    }
    let mut size = bytes as f64 / 1000.0;
    let mut unit = 0;
    while size >= 999.95 && unit + 1 < UNITS.len() {
        size /= 1000.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

fn millis(value: Option<f64>) -> String {
    match value {
        Some(ms) if ms < 1.0 => "<1 ms".into(),
        Some(ms) => format!("{ms:.0} ms"),
        None => "–".into(),
    }
}

fn percent(value: Option<f64>) -> String {
    value.map_or_else(|| "–".into(), |v| format!("{v:.1}%"))
}

fn kbps(value: Option<f64>) -> String {
    value.map_or_else(|| "–".into(), |v| format!("{v:.0} kbps"))
}

fn clock(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_read_naturally() {
        assert_eq!(millis(Some(0.3)), "<1 ms");
        assert_eq!(millis(Some(17.6)), "18 ms");
        assert_eq!(millis(None), "–");
        assert_eq!(percent(Some(1.44)), "1.4%");
        assert_eq!(kbps(Some(57.8)), "58 kbps");
        assert_eq!(bitrate(Some(8437.0)), "8.4 Mbps");
        assert_eq!(bitrate(Some(684.0)), "684 kbps");
        assert_eq!(resolution(1920, 1080), "1920 × 1080");
        assert_eq!(resolution(0, 0), "–");
        assert_eq!(clock(Duration::from_secs(42 * 60 + 17)), "00:42:17");
        assert_eq!(file_size(0), "0 bytes");
        assert_eq!(file_size(1), "1 byte");
        assert_eq!(file_size(999), "999 bytes");
        assert_eq!(file_size(1000), "1.0 kB");
        assert_eq!(file_size(2_437_000), "2.4 MB");
        assert_eq!(file_size(999_990_000), "1.0 GB");
        assert_eq!(file_size(5_000_000_000), "5.0 GB");
    }
}
