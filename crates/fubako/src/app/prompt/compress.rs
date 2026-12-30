//! Asks how a new archive is to be called and what it is to be.

use fubako_core::ops::names;
use fubako_core::{Entry, Location};
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use iced::widget::{Id, Row, checkbox, column, row, text, text_input};
use iced::{Alignment, Element, Length};

use super::Event;
use crate::app::archives::{Pack, Secret, password_field};
use crate::app::dialogs::dialog;
use crate::app::{Message, format, style};
use crate::storage::settings::Packing;

#[derive(Debug)]
pub struct Compress {
    files: Vec<Location>,
    into: Location,
    pub name: String,
    pub packing: Packing,
    pub password: Secret,
    shown: bool,
}

pub fn name_field() -> Id {
    Id::new("archive-name")
}

impl Compress {
    pub fn new(files: &[&Entry], into: &Location, packing: Packing) -> Self {
        let name = match files {
            [only] => only.stem().to_owned(),
            _ => into.file_name().map_or_else(
                || "Archive".to_owned(),
                |name| name.to_string_lossy().into_owned(),
            ),
        };
        Self {
            files: files.iter().map(|file| file.location.clone()).collect(),
            into: into.clone(),
            name,
            packing,
            password: Secret::default(),
            shown: false,
        }
    }

    pub fn update(&mut self, event: Event) {
        match event {
            Event::Name(name) => self.name = name,
            Event::Packing(packing) => self.packing = packing,
            Event::Password(password) => self.password = password,
            Event::ShowPassword(shown) => self.shown = shown,
            _ => {}
        }
    }

    /// Why the archive cannot be called that.
    pub fn objection(&self) -> Option<&'static str> {
        if self.name.is_empty() {
            return names::objection("");
        }
        names::objection(&format!("{}{}", self.name, self.packing.extension()))
    }

    pub fn into_pack(self) -> Pack {
        let locked = self.packing.can_be_locked() && !self.password.0.is_empty();
        Pack {
            files: self.files,
            into: self.into,
            stem: self.name,
            kind: self.packing.kind(),
            password: locked.then_some(self.password),
        }
    }

    pub fn view(
        &self,
        palette: Palette,
        send: impl Fn(Event) -> Message + Copy + 'static,
    ) -> Element<'_, Message> {
        let objection = self.objection();
        let name = text_input("Name", &self.name)
            .id(name_field())
            .on_input(move |name| send(Event::Name(name)))
            .on_submit(send(Event::Submit))
            .size(14)
            .padding(space::S)
            .width(Length::Fill)
            .style(style::input(palette, objection.is_some()));
        let extension = self.packing.extension();
        let color = widget::distinct(palette.muted, extension);
        let name = row![name, text(extension).size(14).color(color)]
            .spacing(space::S)
            .align_y(Alignment::Center);
        let kinds = Packing::ALL.map(|packing| {
            let label = packing.extension().trim_start_matches('.');
            let chosen = packing == self.packing;
            widget::pill(label, chosen, palette, send(Event::Packing(packing)))
        });
        let mut fields = column![name, Row::with_children(kinds).spacing(space::XS)];
        if self.packing.can_be_locked() {
            fields = fields.push(password(
                &self.password,
                self.shown,
                "Password, if it is to have one",
                palette,
                move |password| send(Event::Password(password)),
                move |shown| send(Event::ShowPassword(shown)),
                send(Event::Submit),
            ));
        }
        let title = match self.files.as_slice() {
            [only] => format!("Compress “{}”", only.label()),
            files => format!("Compress {}", format::count(files.len(), "item")),
        };
        let words = objection.unwrap_or("The files stay as they are.");
        let submit = send(Event::Submit);
        let buttons = vec![
            widget::secondary_button("Cancel", palette, Message::Dismissed),
            widget::accent_button("Compress", palette, submit),
        ];
        let fields = fields.spacing(space::M).into();
        dialog(
            (Icon::Archive, palette.accent),
            &title,
            words.to_owned(),
            Some(fields),
            buttons,
            palette,
        )
    }
}

/// A field for a password, which can be shown.
pub fn password<'a>(
    typed: &'a Secret,
    shown: bool,
    hint: &'a str,
    palette: Palette,
    on_input: impl Fn(Secret) -> Message + 'a,
    on_show: impl Fn(bool) -> Message + 'a,
    on_submit: Message,
) -> Element<'a, Message> {
    let field = text_input(hint, &typed.0)
        .id(password_field())
        .on_input(move |text| on_input(Secret(text)))
        .on_submit(on_submit)
        .secure(!shown)
        .size(14)
        .padding(space::S)
        .width(Length::Fill)
        .style(style::input(palette, false));
    let show = checkbox(shown)
        .label("Show the password")
        .on_toggle(on_show)
        .size(16)
        .text_size(13)
        .style(style::check(palette));
    column![field, show].spacing(space::S).into()
}
