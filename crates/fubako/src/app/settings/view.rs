//! How the settings are laid out.

use std::borrow::Cow;
use std::sync::LazyLock;

use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use iced::widget::{
    Column, Row, Space, button, column, container, row, scrollable, svg, text, text_input, toggler,
};
use iced::{Alignment, Color, Element, Length, Padding};

use super::{Draft, Edit, Panel, Section, Standing, command_field, name_field, objection};
use crate::app::keys::Command;
use crate::app::release::Step;
use crate::app::{App, Message, style};
use crate::desktop::terminal::Terminal;
use crate::storage::settings::{Appearance, For, MenuPart, Tool, Typing};

const NAVIGATION: f32 = 150.0;
/// So that the dialog keeps its size from one section to the next.
const HEIGHT: f32 = 380.0;
/// What is left of it under the heading, for a list that scrolls.
const LIST: f32 = 340.0;

impl Section {
    const ALL: [Self; 8] = [
        Self::Appearance,
        Self::Toolbar,
        Self::Files,
        Self::Shortcuts,
        Self::Terminal,
        Self::Actions,
        Self::Desktop,
        Self::About,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Toolbar => "Toolbar",
            Self::Files => "Files",
            Self::Shortcuts => "Shortcuts",
            Self::Terminal => "Terminal",
            Self::Actions => "Context Menu",
            Self::Desktop => "Default App",
            Self::About => "About",
        }
    }

    const fn icon(self) -> Icon {
        match self {
            Self::Appearance => Icon::Light,
            Self::Toolbar => Icon::Toolbar,
            Self::Files => Icon::Folder,
            Self::Shortcuts => Icon::Keyboard,
            Self::Terminal => Icon::Terminal,
            Self::Actions => Icon::List,
            Self::Desktop => Icon::Desktop,
            Self::About => Icon::Info,
        }
    }
}

fn logo() -> svg::Handle {
    static LOGO: LazyLock<svg::Handle> = LazyLock::new(|| {
        svg::Handle::from_memory(include_bytes!(
            "../../../../../packaging/icons/hicolor/scalable/apps/dev.samuelba.Fubako.svg"
        ))
    });
    LOGO.clone()
}

/// What the parts of a section are drawn with.
#[derive(Clone, Copy)]
pub(super) struct Look<F> {
    pub palette: Palette,
    pub send: F,
}

impl<F: Fn(Edit) -> Message + Copy + 'static> Look<F> {
    pub fn words<'a>(self, title: &'a str, words: impl Into<Cow<'a, str>>) -> Column<'a, Message> {
        let words = words.into();
        let mut heading = column![text(title).size(14)].spacing(2);
        if !words.is_empty() {
            heading = heading.push(text(words).size(12).color(self.palette.muted));
        }
        heading
    }

    /// Something that is on or off. It cannot be changed without `edit`.
    fn switch<'a>(
        self,
        title: &'a str,
        words: &'a str,
        on: bool,
        edit: Option<impl Fn(bool) -> Edit + 'a>,
    ) -> Element<'a, Message> {
        let send = self.send;
        let switch = toggler(on)
            .size(20)
            .on_toggle_maybe(edit.map(|edit| move |on| send(edit(on))))
            .style(toggle(self.palette));
        row![self.words(title, words).width(Length::Fill), switch]
            .spacing(space::L)
            .align_y(Alignment::Center)
            .into()
    }

    /// A button or an entry that is shown or not.
    fn part<'a>(
        self,
        icon: Icon,
        name: &'a str,
        shown: bool,
        edit: impl Fn(bool) -> Edit + 'a,
    ) -> Element<'a, Message> {
        row![
            style::icon(icon, 16.0, self.palette.muted),
            self.switch(name, "", shown, Some(edit)),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center)
        .into()
    }

    /// One of a few.
    fn choice<'a, T: Copy + PartialEq>(
        self,
        title: &'a str,
        words: impl Into<Cow<'a, str>>,
        options: &[(&'a str, T)],
        chosen: T,
        edit: fn(T) -> Edit,
    ) -> Element<'a, Message> {
        let pills = options.iter().map(|(label, option)| {
            let message = (self.send)(edit(*option));
            widget::pill(label, *option == chosen, self.palette, message)
        });
        let pills = Row::with_children(pills).spacing(space::XS).wrap();
        column![self.words(title, words), pills]
            .spacing(space::S)
            .into()
    }

    fn input<'a>(
        self,
        hint: &'a str,
        value: &'a str,
        edit: fn(String) -> Edit,
        done: Edit,
    ) -> text_input::TextInput<'a, Message> {
        let send = self.send;
        text_input(hint, value)
            .on_input(move |text| send(edit(text)))
            .on_submit(send(done))
            .size(14)
            .padding(space::S)
            .width(Length::Fill)
    }

    pub fn error<'a>(self, error: &str) -> Element<'a, Message> {
        let color = widget::distinct(self.palette.danger, error);
        text(error.to_owned()).size(12).color(color).into()
    }
}

fn toggle(palette: Palette) -> impl Fn(&iced::Theme, toggler::Status) -> toggler::Style {
    move |theme, status| {
        let (on, faded) = match status {
            toggler::Status::Active { is_toggled } | toggler::Status::Hovered { is_toggled } => {
                (is_toggled, 1.0)
            }
            toggler::Status::Disabled { is_toggled } => (is_toggled, 0.4),
        };
        let (ground, knob) = if on {
            (palette.accent, palette.on_accent)
        } else {
            (palette.surface[2], palette.muted)
        };
        toggler::Style {
            background: ground.scale_alpha(faded).into(),
            background_border_width: 1.0,
            background_border_color: if on {
                Color::TRANSPARENT
            } else {
                palette.muted.scale_alpha(0.6 * faded)
            },
            foreground: knob.scale_alpha(faded).into(),
            ..toggler::default(theme, status)
        }
    }
}

impl App {
    pub(in crate::app) fn settings_view<'a>(
        &'a self,
        panel: &'a Panel,
        send: impl Fn(Edit) -> Message + Copy + 'static,
    ) -> Element<'a, Message> {
        let palette = self.palette;
        let look = Look { palette, send };
        let sections = Section::ALL.map(|section| {
            let chosen = section == panel.section;
            let tone = if chosen {
                palette.accent
            } else {
                palette.muted
            };
            let label = row![
                style::icon(section.icon(), 16.0, tone),
                text(section.name()).size(13),
            ]
            .spacing(space::S)
            .align_y(Alignment::Center);
            button(label)
                .width(Length::Fill)
                .padding([7.0, space::S])
                .style(widget::ghost(palette, chosen.then_some(palette.surface[2])))
                .on_press(send(Edit::Show(section)))
                .into()
        });
        let navigation = Column::with_children(sections)
            .width(NAVIGATION)
            .spacing(space::XS);
        let content = match panel.section {
            Section::Appearance => self.appearance_settings(look),
            Section::Toolbar => self.toolbar_settings(look),
            Section::Files => self.file_settings(look),
            Section::Shortcuts => self.shortcut_settings(panel, look),
            Section::Terminal => self.terminal_settings(panel, look),
            Section::Actions => match &panel.draft {
                Some(draft) => action_settings(draft, look),
                None => self.actions_settings(look),
            },
            Section::Desktop => desktop_settings(panel, look),
            Section::About => self.about(look),
        };
        let close = widget::small_icon_button(
            Icon::Close,
            "Close (Esc)",
            palette,
            Some(Message::Dismissed),
        );
        let heading = row![
            text(panel.section.name()).size(16).width(Length::Fill),
            close
        ]
        .align_y(Alignment::Center);
        row![
            navigation,
            Space::new().height(HEIGHT),
            column![heading, content]
                .spacing(space::L)
                .width(Length::Fill),
        ]
        .spacing(space::M)
        .into()
    }

    fn appearance_settings<'a, F>(&self, look: Look<F>) -> Element<'a, Message>
    where
        F: Fn(Edit) -> Message + Copy + 'static,
    {
        let schemes = [
            ("Like the desktop", Appearance::System),
            ("Light", Appearance::Light),
            ("Dark", Appearance::Dark),
        ];
        let icons = [("Fubako", false), ("The desktop's theme", true)];
        column![
            look.choice(
                "Colors",
                "",
                &schemes,
                self.settings.appearance,
                Edit::Appearance
            ),
            look.choice(
                "Icons of files and folders",
                "Where the desktop's theme has none, Fubako's are shown.",
                &icons,
                self.settings.system_icons,
                Edit::SystemIcons
            ),
        ]
        .spacing(space::XL)
        .into()
    }

    fn toolbar_settings<'a, F>(&self, look: Look<F>) -> Element<'a, Message>
    where
        F: Fn(Edit) -> Message + Copy + 'static,
    {
        let tools = Tool::ALL.map(|tool| {
            let shown = !self.settings.hidden_tools.contains(&tool);
            look.part(tool.icon(), tool.name(), shown, move |on| {
                Edit::Tool(tool, on)
            })
        });
        column![
            look.words(
                "Buttons to show",
                "Their keys work also without them. In a narrow window, those for the terminal, \
                 a new tab and a second pane make room for the path."
            ),
            Column::with_children(tools).spacing(space::M),
        ]
        .spacing(space::L)
        .into()
    }

    fn file_settings<'a, F>(&self, look: Look<F>) -> Element<'a, Message>
    where
        F: Fn(Edit) -> Message + Copy + 'static,
    {
        let settings = &self.settings;
        let typing = [
            ("Show only matches", Typing::Filter),
            ("Go to the first match", Typing::Jump),
        ];
        let mut words = "Only in the folder that is shown.".to_owned();
        if let Some(keys) = self.bindings.hint(Command::Search) {
            words = format!("{words} {keys} searches below it.");
        }
        column![
            look.choice(
                "Typing in a folder",
                words,
                &typing,
                settings.typing,
                Edit::Typing
            ),
            look.switch(
                "Rename with a second click on the name",
                "When the file is selected already and it is no double click.",
                settings.click_renames,
                Some(Edit::ClickRenames)
            ),
            look.switch(
                "Complete names of files in the path",
                "Otherwise only those of folders.",
                settings.complete_files,
                Some(Edit::CompleteFiles)
            ),
            look.switch(
                "Remember how each folder looks",
                "Icons or a list, their size and order. Otherwise all folders look the same.",
                settings.remember_views,
                Some(Edit::RememberViews)
            ),
            look.switch(
                "Show hidden files",
                "",
                settings.show_hidden,
                Some(Edit::Hidden)
            ),
            look.switch(
                "Show pictures of what is in files",
                "For images, videos, documents and what else the system can draw.",
                settings.thumbnails,
                Some(Edit::Thumbnails)
            ),
            look.switch(
                "Show how files are synced",
                "In folders of Syncthing, while it runs.",
                settings.sync,
                Some(Edit::Sync)
            ),
        ]
        .spacing(space::L)
        .into()
    }

    fn terminal_settings<'a, F>(&self, panel: &'a Panel, look: Look<F>) -> Element<'a, Message>
    where
        F: Fn(Edit) -> Message + Copy + 'static,
    {
        let (palette, chosen) = (look.palette, &self.settings.terminal);
        let option = |label: String, terminal: Terminal, on: bool| -> Element<'a, Message> {
            let mark = if on {
                style::icon(Icon::Done, 14.0, palette.accent)
            } else {
                Space::new().width(14).into()
            };
            let color = widget::distinct(palette.text, &label);
            let label = row![mark, text(label).size(13).color(color)]
                .spacing(space::S)
                .align_y(Alignment::Center);
            button(label)
                .width(Length::Fill)
                .padding([6.0, space::S])
                .style(widget::ghost(palette, on.then_some(palette.surface[1])))
                .on_press((look.send)(Edit::Terminal(terminal)))
                .into()
        };
        let mut options = vec![option(
            "The first one found".to_owned(),
            Terminal::Automatic,
            *chosen == Terminal::Automatic,
        )];
        for known in &panel.terminals {
            let on = *chosen == Terminal::Known(*known);
            options.push(option(known.name().to_owned(), Terminal::Known(*known), on));
        }
        if let Terminal::Known(known) = chosen
            && !panel.terminals.contains(known)
        {
            let label = format!("{} (not installed)", known.name());
            options.push(option(label, chosen.clone(), true));
        }
        let own = matches!(chosen, Terminal::Custom(_));
        let line = Terminal::Custom(panel.command.trim().to_owned());
        options.push(option("My own command".to_owned(), line.clone(), own));

        let typed = !panel.command.trim().is_empty();
        let wrong = objection(&panel.command, For::Background).filter(|_| typed);
        let field = look
            .input(
                "foot --working-directory={dir}",
                &panel.command,
                Edit::Command,
                Edit::CommandDone,
            )
            .id(command_field())
            .style(style::input(palette, wrong.is_some()));
        let mut field = row![field].spacing(space::S);
        if typed && wrong.is_none() && *chosen != line {
            let save = (look.send)(Edit::CommandDone);
            field = field.push(widget::accent_button("Use", palette, save));
        }
        let hint = "{dir} stands for the folder.";
        let hint = wrong.map_or_else(
            || text(hint).size(12).color(palette.muted).into(),
            |wrong| look.error(&wrong),
        );
        let keys = self.bindings.hint(Command::Terminal);
        let also = keys.map_or_else(String::new, |keys| format!("Also by {keys}."));
        column![
            look.words("Open in Terminal opens", also),
            Column::with_children(options).spacing(2),
            column![field, hint].spacing(space::XS),
        ]
        .spacing(space::M)
        .into()
    }

    fn actions_settings<F>(&self, look: Look<F>) -> Element<'_, Message>
    where
        F: Fn(Edit) -> Message + Copy + 'static,
    {
        let (palette, send) = (look.palette, look.send);
        let mut list = Column::new().spacing(space::XS);
        for (index, action) in self.settings.actions.iter().enumerate() {
            let line = |words: &str, size: f32, color| {
                let color = widget::distinct(color, words);
                let line = text(words.to_owned()).size(size).color(color);
                container(line.wrapping(text::Wrapping::None)).clip(true)
            };
            let label = column![
                line(&action.name, 13.0, palette.text),
                line(&action.command, 12.0, palette.muted),
            ];
            let change = button(label)
                .width(Length::Fill)
                .padding([5.0, space::S])
                .style(widget::ghost(palette, None))
                .on_press(send(Edit::Action(Some(index))));
            let remove = Some(send(Edit::ActionGone(index)));
            let remove = widget::small_icon_button(Icon::Trash, "Remove", palette, remove);
            list = list.push(row![change, remove].align_y(Alignment::Center));
        }
        let new = send(Edit::Action(None));
        let own = column![
            look.words(
                "Your own entries",
                "Each starts a program with the files that are selected."
            ),
            list,
            widget::secondary_button("Add an Entry", palette, new),
        ]
        .spacing(space::M);
        let parts = MenuPart::ALL.map(|part| {
            let shown = !self.settings.hidden_entries.contains(&part);
            look.part(part.icon(), part.name(), shown, move |on| {
                Edit::MenuPart(part, on)
            })
        });
        let parts = column![
            look.words(
                "Entries to show",
                "Where they make sense. Their keys work also without them."
            ),
            Column::with_children(parts).spacing(space::M),
        ]
        .spacing(space::L);
        // The scrollbar is beside the switches, not over them.
        let all = column![own, parts]
            .spacing(space::XL)
            .padding(Padding::default().right(space::M));
        scrollable(all)
            .width(Length::Fill)
            .height(LIST)
            .direction(style::down())
            .style(style::steady_scroller(palette))
            .into()
    }

    fn about<F>(&self, look: Look<F>) -> Element<'_, Message>
    where
        F: Fn(Edit) -> Message + Copy + 'static,
    {
        let palette = self.palette;
        let version = format!("Version {}", env!("CARGO_PKG_VERSION"));
        let name = column![
            text("Fubako").size(24),
            text(version).size(13).color(palette.muted),
        ];
        let words = self.release_words();
        let color = widget::distinct(palette.muted, &words);
        let mut state = row![text(words).size(13).color(color).width(Length::Fill)]
            .spacing(space::S)
            .align_y(Alignment::Center);
        state = state.push(self.release_news()).push(self.release_action());
        if self.can_look() {
            let ask = Message::Release(Step::Look);
            state = state.push(widget::secondary_button("Look Now", palette, ask));
        }
        let daily = toggler(self.settings.daily_look)
            .size(20)
            .on_toggle(|on| Message::Release(Step::Daily(on)))
            .style(toggle(palette));
        let daily = row![
            look.words(
                "Look for updates every day",
                "It asks GitHub for the latest release."
            )
            .width(Length::Fill),
            daily
        ]
        .spacing(space::L)
        .align_y(Alignment::Center);
        let page = Message::LinkFollowed(env!("CARGO_PKG_REPOSITORY").to_owned());
        column![
            row![svg(logo()).width(64).height(64), name]
                .spacing(space::L)
                .align_y(Alignment::Center),
            text("文箱, a lacquered box for letters and documents. Made by Samuel Bachmann, under the MIT license.")
                .size(13),
            daily,
            state,
            widget::secondary_button("Website", palette, page),
        ]
        .spacing(space::L)
        .into()
    }
}

/// The fields of an action that is being made or changed.
fn action_settings<F>(draft: &Draft, look: Look<F>) -> Element<'_, Message>
where
    F: Fn(Edit) -> Message + Copy + 'static,
{
    let (palette, send) = (look.palette, look.send);
    let plain = style::input(palette, false);
    let name = look
        .input(
            "Name",
            &draft.action.name,
            Edit::ActionName,
            Edit::ActionDone,
        )
        .id(name_field())
        .style(plain);
    let typed = !draft.action.command.trim().is_empty();
    let wrong = objection(&draft.action.command, draft.action.shown_for).filter(|_| typed);
    let command = look
        .input(
            "convert {file} {file}.png",
            &draft.action.command,
            Edit::ActionCommand,
            Edit::ActionDone,
        )
        .style(style::input(palette, wrong.is_some()));
    let hint: Element<'_, Message> = match wrong {
        Some(wrong) => look.error(&wrong),
        None => text(
            "{files} stands for all selected files, {file} for the first, {dir} for the folder.",
        )
        .size(12)
        .color(palette.muted)
        .into(),
    };
    let kinds = [
        ("Everything", For::Everything),
        ("Files", For::Files),
        ("Folders", For::Folders),
        ("The folder itself", For::Background),
    ];
    let shown_for = look.choice(
        "Show it for",
        "",
        &kinds,
        draft.action.shown_for,
        Edit::ActionFor,
    );
    let mut fields =
        column![name, column![command, hint].spacing(space::XS), shown_for,].spacing(space::L);
    if draft.action.shown_for == For::Files {
        let endings = look
            .input(
                "png, jpg (all if empty)",
                &draft.endings,
                Edit::ActionEndings,
                Edit::ActionDone,
            )
            .style(style::input(palette, false));
        fields = fields
            .push(column![look.words("Only with these endings", ""), endings].spacing(space::S));
    }
    let mut buttons = row![widget::secondary_button(
        "Cancel",
        palette,
        send(Edit::ActionLeft)
    )]
    .spacing(space::S);
    if draft.objection().is_none() {
        buttons = buttons.push(widget::accent_button(
            "Save",
            palette,
            send(Edit::ActionDone),
        ));
    }
    let buttons = container(buttons)
        .width(Length::Fill)
        .align_x(Alignment::End);
    fields.push(buttons).into()
}

fn desktop_settings<F>(panel: &Panel, look: Look<F>) -> Element<'_, Message>
where
    F: Fn(Edit) -> Message + Copy + 'static,
{
    let known = panel.standing.is_some() && !panel.busy;
    let Standing {
        installed,
        default,
        cosmic,
        dialogs,
    } = panel.standing.unwrap_or_default();
    let words = if installed || panel.standing.is_none() {
        "Also when a program shows a file in its folder. What opened them before comes back when \
         this is turned off."
    } else {
        "This Fubako is not installed. Its installer has to be run first."
    };
    let can_change = known && (installed || default);
    let mut content = column![look.switch(
        "Open folders with Fubako",
        words,
        default,
        can_change.then_some(Edit::Default as fn(bool) -> Edit)
    )]
    .spacing(space::L);
    content = content.push(look.switch(
        "Open and save dialogs of other programs",
        "Programs that ask the desktop for a file, as Chrome does, show Fubako for it. It counts \
         from your next login on.",
        dialogs,
        (known && (installed || dialogs)).then_some(Edit::Dialogs as fn(bool) -> Edit),
    ));
    if let Some(on) = cosmic {
        content = content.push(look.switch(
            "Stand in for COSMIC Files",
            "COSMIC always starts its own file manager to show a file in its folder. This puts a \
             script named cosmic-files in ~/.local/bin, which starts Fubako instead, also from \
             the launcher. It needs ~/.local/bin to come first on the PATH.",
            on,
            (known && (installed || on)).then_some(Edit::Cosmic as fn(bool) -> Edit),
        ));
    }
    if let Some(error) = &panel.error {
        content = content.push(look.error(error));
    }
    content.into()
}
