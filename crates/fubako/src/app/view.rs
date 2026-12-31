//! How the window is laid out.

use fubako_core::entry::plain;
use fubako_core::{Entry, Error, Guard, Kind, Location};
use fubako_ui::art::Art;
use fubako_ui::icon::Icon;
use fubako_ui::{radius, space, widget};
use iced::widget::{
    Row, button, column, container, responsive, row, space as gap, stack, text, text_input,
};
use iced::{Alignment, Background, Border, Element, Length, Padding};

use super::dragging::{Dragging, Zone};
use super::files::{self, Files};
use super::folder::State;
use super::keys::Command;
use super::sidebar::Leads;
use super::splitter::{self, Colors};
use super::tab::Tab;
use super::{App, Message, changes, columns, drops, format, pathbar, search, sidebar, style};
use crate::storage::views::{GRID_ICONS, LIST_ICONS, Mode};

/// With less than this beside the preview there is no room for the sidebar.
const ROOM_FOR_SIDEBAR: f32 = 560.0;
/// In a narrower window the buttons for what is rarely needed there are left to their keys.
const ROOM_FOR_BUTTONS: f32 = 720.0;
/// How much more it has to be with a second pane.
const ROOM_FOR_PANE: f32 = 260.0;

impl App {
    pub fn view(&self) -> Element<'_, Message> {
        let body = responsive(move |size| {
            let mut room = size.width;
            if self.settings.preview {
                room -= self.glance_width(size.width);
            }
            let sidebar = self.settings.sidebar && room >= self.room_for_sidebar();
            let left = if sidebar { sidebar::WIDTH } else { 0.0 };
            let mut folder = self.folder_area(left, room - left);
            if self.settings.preview {
                let width = self.glance_width(size.width);
                let border = splitter::splitter(
                    Colors {
                        line: self.palette.border,
                        held: self.palette.accent,
                        ground: self.palette.surface[0],
                    },
                    Message::GlanceResized,
                    Message::GlanceSettled,
                );
                folder = row![folder, border, self.glance(width - splitter::WIDTH)].into();
            }
            if sidebar {
                let zone = self.drag.as_ref().and_then(Dragging::zone);
                let drop = sidebar::Drop {
                    dragging: self.drag.is_some(),
                    target: match zone {
                        Some(Zone::Side(section, item)) => Some((section, item)),
                        _ => None,
                    },
                    on_over: |(section, item), over| {
                        Message::DraggedOver(Zone::Side(section, item), over)
                    },
                };
                let side = sidebar::view(
                    &self.sections,
                    &self.spaces,
                    self.tab().location(),
                    self.palette,
                    &drop,
                    &sidebar::Does {
                        go: |leads| match leads {
                            Leads::To(location) => Message::Go(location),
                            Leads::Device(id) => Message::OpenDevice(id),
                            Leads::Connect => Message::ConnectTo,
                        },
                        eject: Message::RemoveDevice,
                        open_tab: Message::OpenTab,
                        menu: Message::PlaceMenu,
                        menu_at: Message::PlaceMenuAt,
                        reorder: Message::MoveBookmark,
                    },
                );
                row![side, folder].into()
            } else {
                folder
            }
        });
        // It has a place also when it is not there, so that the files keep theirs.
        let notice = self.release_notice().unwrap_or_else(|| gap().into());
        let toolbar = responsive(move |size| self.toolbar(size.width >= ROOM_FOR_BUTTONS));
        let toolbar = container(toolbar).height(pathbar::HEIGHT + 2.0 * space::S);
        let window = column![toolbar, self.line(), notice, body];
        let window = match self.choosing_bar() {
            Some(bar) => window.push(self.line()).push(bar),
            None => window,
        };
        let at = self.drag.as_ref().map(|drag| drag.at);
        let window = drops::pointed(window, at);
        let toast = self.toast.as_ref();
        let menu = self.menu.as_ref();
        let layers = [
            self.path_offers(),
            self.jobs_panel(),
            toast.map(|toast| self.pill_at_bottom(&toast.text, toast.action)),
            menu.map(|menu| responsive(move |size| menu.view(size, self.palette)).into()),
            self.dialog(),
        ];
        // Each has its place also when it is not there: with another place, a layer above it
        // would lose its state, and a text field in it the keyboard.
        let layers = layers.map(|layer| layer.unwrap_or_else(|| gap().width(Length::Fill).into()));
        let window = container(stack![window].extend(layers))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::background(self.palette));
        drops::pasting(window, self.device.as_ref())
    }

    /// The least room for the sidebar and the files.
    fn room_for_sidebar(&self) -> f32 {
        if self.other.is_some() {
            ROOM_FOR_SIDEBAR + ROOM_FOR_PANE
        } else {
            ROOM_FOR_SIDEBAR
        }
    }

    /// A line between two parts of the window.
    pub(super) fn line(&self) -> Element<'_, Message> {
        let color = self.palette.border;
        container(gap().height(1))
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(color)),
                ..container::Style::default()
            })
            .into()
    }

    /// A button for a command, whose keys it tells.
    fn command_button(
        &self,
        icon: Icon,
        label: &str,
        active: bool,
        command: Command,
        possible: bool,
    ) -> Element<'_, Message> {
        let label = self.bindings.label(label, command);
        let message = possible.then_some(Message::Command(command));
        widget::icon_button(icon, label, self.palette, active, message)
    }

    fn toolbar(&self, roomy: bool) -> Element<'_, Message> {
        let tab = self.tab();
        let mode = tab.folder.view.mode;
        let up = tab.location().parent().is_some();
        let searching = tab.search().is_some();
        let search = if searching {
            Message::SearchEnds
        } else {
            Message::Command(Command::Search)
        };
        let button = |icon, label, command, possible| {
            self.command_button(icon, label, false, command, possible)
        };
        let whole = self.choosing.is_none();
        row![
            self.command_button(
                Icon::Sidebar,
                "Sidebar",
                self.settings.sidebar,
                Command::ToggleSidebar,
                true
            ),
            button(
                Icon::Back,
                "Back",
                Command::Back,
                tab.can_go_back() || searching
            ),
            button(
                Icon::Forward,
                "Forward",
                Command::Forward,
                tab.can_go_forward()
            ),
            button(Icon::Up, "Up", Command::Up, up),
            self.path_bar(),
            (roomy && whole).then(|| button(Icon::Plus, "New tab", Command::NewTab, true)),
            widget::icon_button(
                Icon::Search,
                self.bindings.label("Search", Command::Search),
                self.palette,
                searching,
                Some(search)
            ),
            self.command_button(
                Icon::Grid,
                "Icons",
                mode == Mode::Grid,
                Command::Show(Mode::Grid),
                true
            ),
            self.command_button(
                Icon::List,
                "List",
                mode == Mode::List,
                Command::Show(Mode::List),
                true
            ),
            (roomy && whole).then(|| self.command_button(
                Icon::DualPane,
                "Second pane",
                self.other.is_some(),
                Command::TogglePanes,
                true
            )),
            self.command_button(
                Icon::Preview,
                "Preview",
                self.settings.preview,
                Command::TogglePreview,
                true
            ),
            widget::icon_button(
                Icon::Menu,
                self.bindings.label("Menu", Command::Menu),
                self.palette,
                false,
                Some(Message::MainMenu)
            ),
        ]
        .spacing(space::XS)
        .padding(space::S)
        .align_y(Alignment::Center)
        .into()
    }

    fn path_bar(&self) -> Element<'_, Message> {
        if let Some(path) = &self.path {
            return pathbar::field(path, self.palette, Message::Path, Message::PathDone);
        }
        let tab = self.tab();
        if let Some(search) = tab.search() {
            return self.search_field(search);
        }
        let target = match self.drag.as_ref().and_then(Dragging::zone) {
            Some(Zone::Crumb(index)) => Some(index),
            _ => None,
        };
        let bar = responsive(move |size| {
            pathbar::buttons(
                pathbar::crumbs(&tab.trail, tab.location(), &self.home, self.trash_empty),
                size.width,
                self.palette,
                &pathbar::Dropping {
                    dragging: self.drag.is_some(),
                    target,
                    on_over: |index, over| Message::DraggedOver(Zone::Crumb(index), over),
                },
                pathbar::Does {
                    go: Message::Go,
                    open_tab: Message::OpenTab,
                    menu: Message::StepMenu,
                    edit: Message::Command(Command::EditPath),
                },
            )
        });
        container(drops::menus(bar, Message::PlaceMenuAt))
            .height(pathbar::HEIGHT)
            .width(Length::Fill)
            .into()
    }

    /// The completions, under the path bar.
    fn path_offers(&self) -> Option<Element<'_, Message>> {
        let path = self.path.as_ref()?;
        pathbar::offers(path, self.palette, Message::Path)?;
        let buttons = |count: f32| space::S + count * (widget::CONTROL + space::XS);
        let offers = responsive(move |size| {
            let more = if self.choosing.is_none() && size.width >= ROOM_FOR_BUTTONS {
                2.0
            } else {
                0.0
            };
            let place = Padding {
                top: space::S + pathbar::HEIGHT + 4.0,
                left: buttons(4.0),
                right: buttons(5.0 + more),
                bottom: 0.0,
            };
            let offers = pathbar::offers(path, self.palette, Message::Path);
            container(offers).padding(place).into()
        });
        Some(offers.into())
    }

    /// A warning that everything can be changed here, with a way out of it to `user`.
    pub(super) fn root_banner(&self, user: Location) -> Element<'_, Message> {
        let palette = self.palette;
        let words = "You are here as root. A mistake can damage the system.";
        let leave = button(text("Leave").size(13).color(palette.text))
            .padding([2.0, space::S])
            .style(widget::ghost(palette, Some(palette.surface[2])))
            .on_press(Message::Go(user));
        let content = row![
            style::icon(Icon::Shield, 16.0, palette.warning),
            text(words).size(13).color(palette.text).width(Length::Fill),
            leave,
        ]
        .spacing(space::S)
        .align_y(Alignment::Center);
        container(content)
            .padding([space::XS + 2.0, space::M])
            .style(move |_| container::Style {
                background: Some(Background::Color(palette.warning.scale_alpha(0.16))),
                ..container::Style::default()
            })
            .into()
    }

    pub(super) fn files<'a>(&'a self, tab: &'a Tab, in_use: bool) -> Element<'a, Message> {
        let id = tab.id;
        let files = Files::new(
            &tab.folder,
            self.palette,
            &self.cut,
            |entry, side| self.picture(entry, side),
            move |event| Message::Files(id, event),
        )
        .pictured(|entry| self.thumb(entry), self.thumbs.scale)
        .marked(|entry| {
            let status = self.sync_status(entry)?;
            Some(super::sync::look(status, self.palette))
        })
        .starred(|entry| self.favorites.contains(entry.destination()))
        .focused(in_use && self.path.is_none())
        .dimmed(!in_use);
        let files = match &self.drag {
            Some(drag) => {
                let spot = match drag.zone() {
                    Some(Zone::Files(over, spot)) if over == id => Some(spot),
                    _ => None,
                };
                files.dragged(spot)
            }
            None => files,
        };
        let mut layers = stack![files];
        if let Some(field) = self.name_field(tab) {
            layers = layers.push(field);
        }
        if let Some(note) = self.note(tab) {
            layers = layers.push(note);
        }
        if let Some(typed) = self.typed.as_ref().filter(|_| in_use) {
            let count = typed.count(self.settings.typing);
            layers = layers.push(self.pill_at_bottom(&format!("{}   {count}", typed.text), None));
        }
        layers.into()
    }

    /// The field for a file's new name, in place of its old one.
    fn name_field<'a>(&'a self, tab: &'a Tab) -> Option<Element<'a, Message>> {
        const HEIGHT: f32 = 26.0;
        const LEAST: f32 = 200.0;
        let renaming = self.renaming.as_ref().filter(|it| it.tab == tab.id)?;
        let folder = &tab.folder;
        let position = folder.position(&renaming.file)?;
        let geometry = folder.geometry();
        let columns = columns::of(folder, folder.size.width);
        let place = geometry.name_place(position, files::name_end(&columns));
        let grid = folder.view.mode == Mode::Grid;
        let top = if grid {
            place.y - 5.0
        } else {
            place.center_y() - HEIGHT / 2.0
        } - folder.scroll;
        if top < 0.0 || top > folder.size.height - HEIGHT {
            return None;
        }
        let width = place
            .width
            .max(LEAST)
            .min(folder.size.width - 2.0 * space::S);
        let left = if grid {
            place.center_x() - width / 2.0
        } else {
            place.x - space::S
        };
        let left = left.clamp(space::S, folder.size.width - width - space::S);
        let palette = self.palette;
        let field = text_input("Name", &renaming.text)
            .id(changes::name_field())
            .on_input(Message::NameEdited)
            .on_submit(Message::NameDone)
            .size(13)
            .padding([4.0, space::S])
            .width(width)
            .align_x(if grid {
                Alignment::Center
            } else {
                Alignment::Start
            })
            .style(style::input(palette, renaming.error.is_some()));
        let mut content = column![field].spacing(space::XS);
        if let Some(error) = &renaming.error {
            let color = widget::distinct(palette.danger, error);
            let error = container(text(error.clone()).size(12).color(color))
                .padding([space::XS, space::S])
                .style(widget::floating(palette));
            content = content.push(error);
        }
        Some(
            container(content)
                .padding(Padding::default().top(top).left(left))
                .into(),
        )
    }

    pub(super) fn art(&self, entry: &Entry) -> Art {
        if entry.kind == Kind::Folder {
            if let Some(art) = self.special.get(entry.destination()) {
                return *art;
            }
            if entry
                .target
                .as_ref()
                .is_some_and(|target| !target.is_local())
            {
                return Art::ServerFolder;
            }
        }
        Art::of(&entry.content_type, &entry.name)
    }

    /// Words in place of files that are not there.
    fn note<'a>(&'a self, tab: &'a Tab) -> Option<Element<'a, Message>> {
        let folder = &tab.folder;
        if !folder.is_empty() {
            return None;
        }
        let palette = self.palette;
        let (icon, tone, title, more) = match &folder.state {
            State::Loading if !tab.slow => return None,
            State::Loading => {
                let words = if folder.results {
                    "Searching…"
                } else {
                    "Loading…"
                };
                (Icon::Waiting, palette.muted, words.to_owned(), None)
            }
            State::Ready if !folder.filter().is_empty() => {
                let title = format!("Nothing here has “{}” in its name", folder.filter());
                (Icon::Search, palette.muted, title, None)
            }
            State::Ready if folder.results => {
                let search = tab.search()?;
                let outcome = search.outcome?;
                let text = search.text.trim();
                let title = if folder.everywhere {
                    format!("Nothing on this computer is named “{text}”")
                } else {
                    let name = self.name_of(tab.location());
                    format!("Nothing in “{name}” is named “{text}”")
                };
                let hidden = self.hidden_note("Hidden files were left out", "includes them");
                let hidden = (!folder.show_hidden).then_some(hidden);
                let more = search::closed(outcome.closed).or(hidden);
                (Icon::Search, palette.muted, title, more)
            }
            State::Ready if folder.location.is_favorites() && folder.held_back() == 0 => {
                let more =
                    "“Add to Favorites” in the context menu of a file or folder puts it here";
                let title = "No favorites yet".to_owned();
                (Icon::Star, palette.muted, title, Some(more.to_owned()))
            }
            State::Ready => {
                let nothing = self.choosing.as_ref().filter(|_| folder.held_back() > 0);
                let title = if let Some(choosing) = nothing {
                    choosing.nothing()
                } else if folder.location.is_trash() {
                    "The trash is empty"
                } else {
                    "This folder is empty"
                };
                let hidden = folder.hidden();
                let hidden = (hidden > 0).then(|| {
                    let count = format::count(hidden, "hidden file");
                    self.hidden_note(&count, "shows them")
                });
                (Icon::FolderOpen, palette.muted, title.to_owned(), hidden)
            }
            State::Failed(error) => {
                let icon = match error {
                    Error::Denied => Icon::Lock,
                    _ => Icon::Warning,
                };
                let name = self.name_of(tab.location());
                let title = format!("“{name}” cannot be shown");
                let words = match error {
                    // The user did not want to log in after all.
                    Error::Cancelled => Error::NotMounted.to_string(),
                    error => error.to_string(),
                };
                (icon, palette.warning, title, Some(words))
            }
        };
        let mut note = column![
            style::icon(icon, 40.0, tone.scale_alpha(0.8)),
            text(title).size(15),
        ]
        .spacing(space::S)
        .align_x(Alignment::Center);
        if let Some(more) = more {
            note = note.push(text(more).size(13).style(style::muted(palette)));
        }
        if let State::Failed(error) = &tab.folder.state
            && !tab.location().is_local()
        {
            let label = match error {
                Error::Cancelled | Error::NotMounted => "Connect",
                _ => "Try Again",
            };
            let again = Message::Command(Command::Reload);
            note = note.push(widget::secondary_button(label, palette, again));
        }
        Some(
            container(note)
                .padding(space::XL)
                .center(Length::Fill)
                .into(),
        )
    }

    /// `words` and what the keys for hidden files do about it.
    fn hidden_note(&self, words: &str, does: &str) -> String {
        match self.bindings.hint(Command::ToggleHidden) {
            Some(keys) => format!("{words} ({keys} {does})"),
            None => words.to_owned(),
        }
    }

    pub(super) fn list_header<'a>(&'a self, tab: &'a Tab) -> Element<'a, Message> {
        let palette = self.palette;
        let sort = tab.folder.view.sort;
        let columns = columns::of(&tab.folder, tab.folder.size.width);
        let titles = columns.into_iter().map(|(column, width)| {
            let sorted = column.sort().is_some_and(|by| by == sort.by);
            let color = if sorted { palette.text } else { palette.muted };
            let mut title = row![
                text(column.title())
                    .size(12)
                    .color(color)
                    .wrapping(text::Wrapping::None)
            ]
            .spacing(space::XS)
            .align_y(Alignment::Center);
            if sorted {
                let icon = if sort.reversed {
                    Icon::Expand
                } else {
                    Icon::Collapse
                };
                title = title.push(style::icon(icon, 12.0, palette.accent));
            }
            button(title)
                .width(width)
                .padding([5.0, space::S])
                .style(widget::ghost(palette, None))
                .on_press_maybe(column.sort().map(Message::SortBy))
                .into()
        });
        let header = container(Row::with_children(titles))
            .width(Length::Fill)
            .height(files::HEADER)
            .padding(Padding::default().left(space::S))
            .align_y(Alignment::Center);
        drops::menus(header, Message::HeaderMenu)
    }

    pub(super) fn status_bar<'a>(&'a self, tab: &'a Tab) -> Element<'a, Message> {
        let palette = self.palette;
        let words = |words: String| {
            let color = widget::distinct(palette.muted, &words);
            text(words)
                .size(12)
                .wrapping(text::Wrapping::None)
                .color(color)
        };
        let view = tab.folder.view;
        let (zoom, most) = match view.mode {
            Mode::Grid => (view.grid_zoom, GRID_ICONS.len() - 1),
            Mode::List => (view.list_zoom, LIST_ICONS.len() - 1),
        };
        let zoom_button = |icon, label, possible: bool, steps| {
            let command = Command::Zoom(steps);
            let message = possible.then_some(Message::Command(command));
            let label = self.bindings.label(label, command);
            widget::small_icon_button(icon, label, palette, message)
        };
        let mut bar = row![
            container(words(summary(tab)))
                .width(Length::Fill)
                .clip(true)
        ]
        .spacing(space::S)
        .align_y(Alignment::Center);
        if let Some(note) = self.sync_note(tab) {
            bar = bar.push(note);
        }
        if let Some(free) = tab.free {
            bar = bar.push(words(format!("{} free", format::size(free))));
        }
        bar.push(widget::small_icon_toggle(
            Icon::Shown,
            self.bindings.label("Hidden files", Command::ToggleHidden),
            palette,
            self.settings.show_hidden,
            Some(Message::Command(Command::ToggleHidden)),
        ))
        .push(zoom_button(Icon::Minus, "Smaller", zoom > 0, -1))
        .push(zoom_button(Icon::Plus, "Larger", zoom < most, 1))
        .padding([3.0, space::M])
        .into()
    }

    /// A short note over the lower end of the files.
    fn pill_at_bottom(
        &self,
        words: &str,
        action: Option<(&'static str, Command)>,
    ) -> Element<'_, Message> {
        let palette = self.palette;
        let words = plain(words).into_owned();
        let color = widget::distinct(palette.text, &words);
        let mut content = row![text(words).size(13).color(color)].align_y(Alignment::Center);
        if let Some((label, command)) = action {
            let action = button(text(label).size(13).color(palette.accent_text))
                .padding([2.0, space::S])
                .style(widget::ghost(palette, None))
                .on_press(Message::Command(command));
            content = content.push(action).spacing(space::S);
        }
        let pill = container(content)
            .padding([space::S, space::L])
            .style(move |_| container::Style {
                text_color: Some(palette.text),
                background: Some(Background::Color(palette.surface[2])),
                border: Border {
                    color: palette.accent.scale_alpha(0.5),
                    width: 1.0,
                    radius: radius::PILL.into(),
                },
                ..container::Style::default()
            });
        container(pill)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding::default().bottom(space::L * 2.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::End)
            .into()
    }
}

/// What the status bar says about the files.
fn summary(tab: &Tab) -> String {
    let folder = &tab.folder;
    if let Some(search) = tab.search().filter(|_| folder.results)
        && folder.selected_count() == 0
    {
        return search::summary(tab, search);
    }
    if folder.state != State::Ready {
        return String::new();
    }
    let selection = folder.selection();
    let size = |entries: &[&Entry]| {
        let sizes = entries.iter().filter_map(|entry| entry.size);
        sizes.reduce(u64::saturating_add)
    };
    match selection.as_slice() {
        [] => {
            let items = format::count(folder.len(), "item");
            match folder.hidden() {
                0 => items,
                hidden => format!("{items}, {hidden} hidden"),
            }
        }
        [only] => {
            let size = only.size.map(|size| format!(" ({})", format::size(size)));
            let guard = match only.guard {
                Some(Guard::ReadOnly) => ", which you cannot change",
                Some(Guard::Closed) => ", which you have no access to",
                None => "",
            };
            format!(
                "“{}” selected{}{guard}",
                only.name,
                size.unwrap_or_default()
            )
        }
        many => {
            let folders = many.iter().filter(|entry| entry.is_folder()).count();
            let mut words = format!("{} selected", format::count(many.len(), "item"));
            if let Some(size) = size(many) {
                // The folders' contents are not counted.
                let of = if folders > 0 { " in files" } else { "" };
                words = format!("{words} ({}{of})", format::size(size));
            }
            words
        }
    }
}
