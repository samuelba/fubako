//! How the status of synced files looks.

use fubako_core::entry::plain;
use fubako_sync::{Device, Folder, Status};
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, radius, space, widget};
use iced::widget::{Column, container, row, text, tooltip};
use iced::{Alignment, Background, Border, Color, Element};

use super::super::tab::Tab;
use super::super::{App, Message, style};

/// How many errors are listed.
const MOST_ERRORS: usize = 3;

/// The icon and color of a status.
pub fn look(status: Status, palette: Palette) -> (Icon, Color) {
    match status {
        Status::Synced => (Icon::Done, palette.success),
        Status::Syncing => (Icon::Sync, palette.warning),
        Status::Waiting => (Icon::More, palette.warning),
        Status::Error => (Icon::Close, palette.danger),
        Status::Paused => (Icon::Pause, palette.muted),
        Status::Ignored => (Icon::Minus, palette.muted),
        Status::Local => (Icon::Minus, palette.warning),
    }
}

/// `1 change`, `12 changes`: files can also be there to be removed.
fn changes(count: u64) -> String {
    match count {
        1 => "1 change".to_owned(),
        _ => format!("{count} changes"),
    }
}

fn state_of(folder: &Folder) -> String {
    match (folder.status, folder.percent) {
        (None, _) => "Not known yet".to_owned(),
        (Some(Status::Syncing), Some(percent)) => format!("Syncing, {percent} %"),
        (Some(Status::Local), _) if folder.local > 0 => {
            format!("{} only on this computer", changes(folder.local))
        }
        (Some(status), _) => status.label().to_owned(),
    }
}

fn state_of_device(device: &Device) -> String {
    let name = plain(&device.name);
    match (device.connected, device.needs) {
        (false, _) => format!("{name}: not connected"),
        (true, None) => format!("{name}: connected"),
        (true, Some(0)) => format!("{name}: up to date"),
        (true, Some(count)) => format!("{name}: {} to go", changes(count)),
    }
}

/// What the hint says about a folder, line by line. The first is its name.
pub fn details(folder: &Folder) -> Vec<String> {
    let mut lines = vec![format!("“{}” in Syncthing", plain(&folder.name))];
    lines.push(match folder.needs {
        0 => state_of(folder),
        count => format!("{}, {} to come", state_of(folder), changes(count)),
    });
    let errors = folder.errors.iter().take(MOST_ERRORS);
    lines.extend(errors.map(|error| plain(error).into_owned()));
    lines.extend(folder.devices.iter().map(state_of_device));
    lines
}

impl App {
    /// The status of the only file selected or, without one, of the folder shown, with more
    /// about the synced folder in a hint.
    pub(in super::super) fn sync_note<'a>(&'a self, tab: &'a Tab) -> Option<Element<'a, Message>> {
        let palette = self.palette;
        let selection = tab.folder.selection();
        let (synced, status) = if let [only] = selection.as_slice() {
            (self.synced(only.destination())?, self.sync_status(only)?)
        } else {
            let synced = self.synced(tab.location())?;
            (synced, synced.folder.status?)
        };
        let is_file = selection.len() == 1 && !synced.spot.place.is_empty();
        let words = if is_file {
            status.label().to_owned()
        } else {
            state_of(synced.folder)
        };
        let (icon, color) = look(status, palette);
        let shade = widget::distinct(palette.muted, &words);
        let note = row![
            style::icon(icon, 12.0, color),
            text(words)
                .size(12)
                .wrapping(text::Wrapping::None)
                .color(shade)
        ]
        .spacing(space::XS)
        .align_y(Alignment::Center);
        let lines = details(synced.folder).into_iter().enumerate();
        let lines = lines.map(|(index, line)| {
            let color = if index == 0 {
                palette.text
            } else {
                palette.muted
            };
            let color = widget::distinct(color, &line);
            text(line).size(12).color(color).into()
        });
        let hint = container(Column::with_children(lines).spacing(space::XS))
            .max_width(420)
            .padding([space::S, space::M])
            .style(move |_| container::Style {
                background: Some(Background::Color(palette.surface[2])),
                border: Border {
                    color: palette.border,
                    width: 1.0,
                    radius: radius::CONTROL.into(),
                },
                ..container::Style::default()
            });
        let note = tooltip(note, hint, tooltip::Position::Top);
        Some(note.gap(space::S).into())
    }
}
