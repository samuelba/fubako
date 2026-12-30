//! How the window is laid out.

use fubako_core::{Entry, Error, Kind};
use fubako_ui::art::Art;
use fubako_ui::icon::Icon;
use fubako_ui::{radius, space, widget};
use iced::widget::{
    Row, button, column, container, mouse_area, responsive, row, space as gap, stack, text,
};
use iced::{Alignment, Background, Border, Element, Length, Padding};

use super::files::{self, Files};
use super::folder::State;
use super::keys::Command;
use super::tab::Tab;
use super::{App, Message, columns, format, pathbar, sidebar, style};
use crate::storage::views::{GRID_ICONS, LIST_ICONS, Mode};

/// Windows narrower than this have no room for the sidebar.
const ROOM_FOR_SIDEBAR: f32 = 700.0;

impl App {
    pub fn view(&self) -> Element<'_, Message> {
        let body = responsive(move |size| {
            let folder = self.folder_area();
            if self.settings.sidebar && size.width >= ROOM_FOR_SIDEBAR {
                let side = sidebar::view(
                    &self.sections,
                    self.tab().location(),
                    self.palette,
                    Message::Go,
                    Message::OpenTab,
                );
                row![side, folder].into()
            } else {
                folder
            }
        });
        let window = column![self.toolbar(), self.line(), body];
        let mut layers = stack![window];
        if let Some(offers) = self.path_offers() {
            layers = layers.push(offers);
        }
        if let Some(toast) = &self.toast {
            layers = layers.push(self.pill_at_bottom(toast.text.clone()));
        }
        container(layers)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::background(self.palette))
            .into()
    }

    /// A line between two parts of the window.
    fn line(&self) -> Element<'_, Message> {
        let color = self.palette.border;
        container(gap().height(1))
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(color)),
                ..container::Style::default()
            })
            .into()
    }

    fn command_button(
        &self,
        icon: Icon,
        label: &'static str,
        active: bool,
        command: Option<Command>,
    ) -> Element<'_, Message> {
        let message = command.map(Message::Command);
        widget::icon_button(icon, label, self.palette, active, message)
    }

    fn toolbar(&self) -> Element<'_, Message> {
        let tab = self.tab();
        let mode = tab.folder.view.mode;
        let up = tab.location().parent().is_some();
        let when = |possible: bool, command| possible.then_some(command);
        let button = |icon, label, command| self.command_button(icon, label, false, command);
        row![
            self.command_button(
                Icon::Sidebar,
                "Sidebar (F9)",
                self.settings.sidebar,
                Some(Command::ToggleSidebar)
            ),
            button(
                Icon::Back,
                "Back (Alt+Left)",
                when(tab.can_go_back(), Command::Back)
            ),
            button(
                Icon::Forward,
                "Forward (Alt+Right)",
                when(tab.can_go_forward(), Command::Forward)
            ),
            button(Icon::Up, "Up (Alt+Up)", when(up, Command::Up)),
            self.path_bar(),
            self.command_button(
                Icon::Grid,
                "Icons (Ctrl+1)",
                mode == Mode::Grid,
                Some(Command::Show(Mode::Grid))
            ),
            self.command_button(
                Icon::List,
                "List (Ctrl+2)",
                mode == Mode::List,
                Some(Command::Show(Mode::List))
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
        let bar = responsive(move |size| {
            pathbar::buttons(
                pathbar::crumbs(&tab.trail, tab.location(), &self.home),
                size.width,
                self.palette,
                Message::Go,
                Message::Command(Command::EditPath),
            )
        });
        container(bar)
            .height(pathbar::HEIGHT)
            .width(Length::Fill)
            .into()
    }

    /// The completions, under the path bar.
    fn path_offers(&self) -> Option<Element<'_, Message>> {
        let path = self.path.as_ref()?;
        let offers = pathbar::offers(path, self.palette, Message::Path)?;
        let buttons = |count: f32| count * (widget::CONTROL + space::XS);
        let place = Padding {
            top: space::S + pathbar::HEIGHT + 4.0,
            left: space::S + buttons(4.0),
            right: space::S + buttons(2.0),
            bottom: 0.0,
        };
        Some(container(offers).padding(place).into())
    }

    fn tab_strip(&self) -> Element<'_, Message> {
        let palette = self.palette;
        let tabs = self.tabs.iter().enumerate().map(|(index, tab)| {
            let shown = index == self.current;
            let color = if shown { palette.text } else { palette.muted };
            let name = self.name_of(tab.location());
            let color = widget::distinct(color, &name);
            let name = text(name)
                .size(13)
                .color(color)
                .wrapping(text::Wrapping::None);
            let close = widget::small_icon_button(
                Icon::Close,
                "Close (Ctrl+W)",
                palette,
                Some(Message::CloseTab(tab.id)),
            );
            let content = row![container(name).clip(true).width(Length::Fill), close]
                .spacing(space::XS)
                .align_y(Alignment::Center);
            let tab_button = button(content)
                .padding(Padding {
                    left: space::M,
                    right: space::XS,
                    top: 3.0,
                    bottom: 3.0,
                })
                .width(Length::Fill)
                .style(widget::ghost(palette, shown.then_some(palette.surface[2])))
                .on_press(Message::ShowTab(tab.id));
            let slot = container(tab_button).max_width(240);
            mouse_area(slot)
                .on_middle_press(Message::CloseTab(tab.id))
                .into()
        });
        let new = widget::small_icon_button(
            Icon::Plus,
            "New tab (Ctrl+T)",
            palette,
            Some(Message::Command(Command::NewTab)),
        );
        Row::with_children(tabs)
            .push(new)
            .spacing(space::XS)
            .padding([space::XS, space::S])
            .align_y(Alignment::Center)
            .into()
    }

    /// The tabs, the files of the current one, and the status bar.
    fn folder_area(&self) -> Element<'_, Message> {
        let tab = self.tab();
        let list = tab.folder.view.mode == Mode::List;
        let mut area = column![];
        if self.tabs.len() > 1 {
            area = area.push(self.tab_strip()).push(self.line());
        }
        if list && !tab.folder.is_empty() {
            area = area.push(self.list_header(tab)).push(self.line());
        }
        area.push(self.files(tab))
            .push(self.line())
            .push(self.status_bar(tab))
            .into()
    }

    fn files<'a>(&'a self, tab: &'a Tab) -> Element<'a, Message> {
        let id = tab.id;
        let files = Files::new(
            &tab.folder,
            self.palette,
            |entry| self.art(entry),
            move |event| Message::Files(id, event),
        )
        .focused(self.path.is_none());
        let mut layers = stack![files];
        if let Some(note) = self.note(tab) {
            layers = layers.push(note);
        }
        if let Some(typed) = &self.typed {
            let found = typed.matches.len();
            let count = match found {
                0 => "nothing here".to_owned(),
                1 => "1 match".to_owned(),
                _ => format!("{} of {found}", typed.at + 1),
            };
            layers = layers.push(self.pill_at_bottom(format!("{}   {count}", typed.text)));
        }
        layers.into()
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
            State::Loading => (Icon::Waiting, palette.muted, "Loading…".to_owned(), None),
            State::Ready if !folder.filter().is_empty() => {
                let title = format!("Nothing here has “{}” in its name", folder.filter());
                (Icon::Search, palette.muted, title, None)
            }
            State::Ready => {
                let title = if folder.location.is_trash() {
                    "The trash is empty"
                } else {
                    "This folder is empty"
                };
                let hidden = folder.hidden();
                let hidden = (hidden > 0).then(|| {
                    let count = format::count(hidden, "hidden file");
                    format!("{count} (Ctrl+H shows them)")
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
                (icon, palette.warning, title, Some(error.to_string()))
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
        Some(
            container(note)
                .padding(space::XL)
                .center(Length::Fill)
                .into(),
        )
    }

    fn list_header<'a>(&'a self, tab: &'a Tab) -> Element<'a, Message> {
        let palette = self.palette;
        let sort = tab.folder.view.sort;
        let trash = tab.location().is_trash();
        let columns = columns::fitting(tab.folder.size.width, trash);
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
        container(Row::with_children(titles))
            .height(files::HEADER)
            .padding(Padding::default().left(space::S))
            .align_y(Alignment::Center)
            .into()
    }

    fn status_bar<'a>(&'a self, tab: &'a Tab) -> Element<'a, Message> {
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
            let message = possible.then_some(Message::Command(Command::Zoom(steps)));
            widget::small_icon_button(icon, label, palette, message)
        };
        let mut bar = row![
            container(words(summary(tab)))
                .width(Length::Fill)
                .clip(true)
        ]
        .spacing(space::S)
        .align_y(Alignment::Center);
        if let Some(free) = tab.free {
            bar = bar.push(words(format!("{} free", format::size(free))));
        }
        bar.push(widget::small_icon_toggle(
            Icon::Shown,
            "Hidden files (Ctrl+H)",
            palette,
            self.settings.show_hidden,
            Some(Message::Command(Command::ToggleHidden)),
        ))
        .push(zoom_button(Icon::Minus, "Smaller (Ctrl+−)", zoom > 0, -1))
        .push(zoom_button(Icon::Plus, "Larger (Ctrl++)", zoom < most, 1))
        .padding([3.0, space::M])
        .into()
    }

    /// A short note over the lower end of the files.
    fn pill_at_bottom(&self, words: String) -> Element<'_, Message> {
        let palette = self.palette;
        let color = widget::distinct(palette.text, &words);
        let pill = container(text(words).size(13).color(color))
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
        [only] => match only.size {
            Some(size) => format!("“{}” selected ({})", only.name, format::size(size)),
            None => format!("“{}” selected", only.name),
        },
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
