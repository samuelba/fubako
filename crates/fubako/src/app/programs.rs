//! Programs as they show in menus and dialogs, with their icons.

use fubako_core::apps::{self, App, Icon as Named};
use fubako_core::icons::Icons;
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use iced::widget::{button, row, text};
use iced::{Alignment, Element, Length};

use super::icons::{self, Picture};
use super::style;

/// The height of a program in a list.
pub const ROW: f32 = 34.0;
/// The size its icon is looked up for.
const ICON: i32 = 20;

#[derive(Debug, Clone)]
pub struct Program {
    pub id: String,
    pub name: String,
    picture: Option<Picture>,
}

impl Program {
    #[cfg(test)]
    pub fn named(name: &str) -> Self {
        Self {
            id: format!("{name}.desktop"),
            name: name.to_owned(),
            picture: None,
        }
    }

    #[cfg(test)]
    pub fn drawn(self, art: fubako_ui::art::Art) -> Self {
        Self {
            picture: Some(Picture::Drawn(art.handle(20.0))),
            ..self
        }
    }

    pub fn picture<'a, Message: 'a>(&self, side: f32, palette: Palette) -> Element<'a, Message> {
        match &self.picture {
            Some(picture) => icons::view(picture.clone(), side),
            None => style::icon(Icon::Package, side, palette.muted),
        }
    }

    /// The program as a row of a list, with a `note` at its end.
    pub fn row<'a, Message: Clone + 'a>(
        &self,
        note: Option<&'a str>,
        chosen: bool,
        palette: Palette,
        on_press: Message,
    ) -> Element<'a, Message> {
        let color = widget::distinct(palette.text, &self.name);
        let name = text(self.name.clone())
            .size(13)
            .color(color)
            .width(Length::Fill)
            .wrapping(text::Wrapping::None);
        #[allow(clippy::cast_precision_loss)] // it is small
        let picture = self.picture(ICON as f32, palette);
        let note = note.map(|note| text(note).size(12).color(palette.muted));
        let content = row![picture, name, note]
            .spacing(space::S + 2.0)
            .align_y(Alignment::Center);
        button(content)
            .width(Length::Fill)
            .height(ROW)
            .padding([7.0, space::S])
            .style(widget::ghost(palette, chosen.then_some(palette.surface[2])))
            .on_press(on_press)
            .into()
    }
}

/// The picture of a program for this size and scale. Blocks while it is read.
pub fn look_up(icons: &Icons, icon: &Named, (side, scale): (i32, i32)) -> Option<Picture> {
    let path = match icon {
        Named::Named(names) => icons.find(names, side, scale)?,
        Named::At(path) => path,
    };
    // Reading a pipe could wait forever.
    path.is_file().then(|| icons::load(path)).flatten()
}

/// `apps` with their icons for a window with this scale. Blocks while they are read.
pub fn dress(apps: Vec<App>, scale: f32) -> Vec<Program> {
    #[allow(clippy::cast_possible_truncation)] // 1 to 4
    let scale = scale.ceil().clamp(1.0, 4.0) as i32;
    let icons = (!apps.is_empty()).then(Icons::of_programs);
    let picture = |icon: &Named| look_up(icons.as_ref()?, icon, (ICON, scale));
    let dressed = apps.into_iter().map(|app| Program {
        picture: app.icon.as_ref().and_then(picture),
        id: app.id,
        name: app.name,
    });
    dressed.collect()
}

/// The programs for one kind of file, and all others.
#[derive(Debug, Clone, Default)]
pub struct Choice {
    pub listed: Vec<Program>,
    pub others: Vec<Program>,
    /// The first of those listed is the one files are opened in.
    pub has_usual: bool,
}

impl Choice {
    /// Blocks while it is looked up.
    pub fn of(kind: &str, scale: f32) -> Self {
        let choice = apps::choice(kind);
        let count = choice.listed.len();
        let all = choice.listed.into_iter().chain(choice.others).collect();
        let mut listed = dress(all, scale);
        let others = listed.split_off(count);
        Self {
            listed,
            others,
            has_usual: choice.has_usual,
        }
    }
}
