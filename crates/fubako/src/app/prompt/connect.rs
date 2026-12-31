//! Asks for the address of a server.

use fubako_core::{Error, Location, mount};
use fubako_ui::icon::Icon;
use fubako_ui::{Palette, space, widget};
use iced::widget::{Id, button, column, container, row, text, text_input};
use iced::{Alignment, Element, Length};

use super::Event;
use crate::app::dialogs::dialog;
use crate::app::{Message, style};
use crate::storage::settings::Settings;

#[derive(Debug, Default)]
pub struct Connect {
    pub address: String,
    error: Option<String>,
}

pub fn field() -> Id {
    Id::new("server-address")
}

/// The address meant by `text`, which may be as Windows writes it, or only a server's name.
pub fn server(text: &str) -> Result<Location, String> {
    let text = text.trim();
    let text = match text.strip_prefix(r"\\") {
        // Windows escapes nothing.
        Some(share) => share.replace('%', "%25").replace('\\', "/"),
        None => text.strip_prefix("//").unwrap_or(text).to_owned(),
    };
    let (scheme, rest) = text.split_once("://").unwrap_or(("smb", &text));
    let scheme = match &*scheme.to_lowercase() {
        "http" => "dav".to_owned(),
        "https" => "davs".to_owned(),
        "ssh" => "sftp".to_owned(),
        "cifs" => "smb".to_owned(),
        other => other.to_owned(),
    };
    let (server, path) = rest.split_once('/').unwrap_or((rest, ""));
    if server.is_empty() || server.ends_with('@') {
        return Err("The name of a server is missing".to_owned());
    }
    if matches!(
        &*scheme,
        "file" | "admin" | "trash" | "recent" | "favorites"
    ) {
        return Err("That is no address of a server".to_owned());
    }
    if !mount::supports(&scheme) {
        return Err(Error::Unsupported(scheme).to_string());
    }
    let path = path.replace(' ', "%20");
    let address = Location::from_uri(&format!("{scheme}://{server}/{path}"));
    address.ok_or_else(|| "That is no address".to_owned())
}

impl Connect {
    /// Tells where to go, once that is known.
    pub fn update(&mut self, event: Event, settings: &mut Settings) -> Option<Location> {
        match event {
            Event::Address(address) => {
                self.address = address;
                self.error = None;
            }
            Event::Pick(index) => return Location::from_uri(settings.servers.get(index)?),
            Event::Forget(index) => {
                let forgotten = settings.servers.get(index).cloned();
                settings.change(|settings| {
                    settings.servers.retain(|it| Some(it) != forgotten.as_ref());
                });
            }
            Event::Submit => match server(&self.address) {
                Ok(server) => return Some(server),
                Err(error) => self.error = Some(error),
            },
            _ => {}
        }
        None
    }

    pub fn view<'a>(
        &'a self,
        servers: &'a [String],
        palette: Palette,
        send: impl Fn(Event) -> Message + Copy + 'static,
    ) -> Element<'a, Message> {
        let address = text_input("smb://server/share", &self.address)
            .id(field())
            .on_input(move |address| send(Event::Address(address)))
            .on_submit(send(Event::Submit))
            .size(14)
            .padding(space::S)
            .width(Length::Fill)
            .style(style::input(palette, self.error.is_some()));
        let mut fields = column![address].spacing(space::M);
        if !servers.is_empty() {
            let title = text("Used before").size(12).color(palette.muted);
            let mut list = column![title].spacing(2);
            for (index, server) in servers.iter().enumerate() {
                let shown = Location::from_uri(server).map(|it| it.display());
                let shown = shown.unwrap_or_else(|| server.clone());
                let color = widget::distinct(palette.text, &shown);
                let label = text(shown)
                    .size(13)
                    .color(color)
                    .wrapping(text::Wrapping::None);
                let content = row![
                    style::icon(Icon::Server, 16.0, palette.muted),
                    container(label).clip(true).width(Length::Fill),
                ]
                .spacing(space::S)
                .align_y(Alignment::Center);
                let entry = button(content)
                    .width(Length::Fill)
                    .padding([6.0, space::S])
                    .style(widget::ghost(palette, None))
                    .on_press(send(Event::Pick(index)));
                let forget = send(Event::Forget(index));
                let forget =
                    widget::small_icon_button(Icon::Close, "Forget", palette, Some(forget));
                list = list.push(row![entry, forget].align_y(Alignment::Center));
            }
            fields = fields.push(list);
        }
        let usual = "Windows shares and NAS begin with smb://, others with sftp://, davs://, \
                     ftp:// or nfs://.";
        let words = self.error.as_deref().unwrap_or(usual).to_owned();
        let buttons = vec![
            widget::secondary_button("Cancel", palette, Message::Dismissed),
            widget::accent_button("Connect", palette, send(Event::Submit)),
        ];
        dialog(
            (Icon::Server, palette.accent),
            "Connect to a server",
            words,
            Some(fields.into()),
            buttons,
            palette,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_understood_as_people_write_them() {
        if !mount::supports("smb") {
            return;
        }
        for (text, meant) in [
            ("nas", "smb://nas/"),
            (" smb://nas/My Files ", "smb://nas/My%20Files"),
            (r"\\nas\photos\2026", "smb://nas/photos/2026"),
            ("//nas/photos", "smb://nas/photos"),
            ("SMB://me:secret@nas/x", "smb://me@nas/x"),
        ] {
            let meant = Location::from_uri(meant).unwrap();
            assert_eq!(server(text), Ok(meant), "{text}");
        }
        for text in ["", "smb://", "smb://me@/x", "file:///etc", "gopher://x"] {
            assert!(server(text).is_err(), "{text}");
        }
    }
}
