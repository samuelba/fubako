//! How the preview is drawn.

use fubako_core::content::audio::Audio;
use fubako_core::content::color::Colored;
use fubako_core::entry::plain;
use fubako_core::{Entry, Location};
use fubako_ui::icon::Icon;
use fubako_ui::widget::{distinct, readable};
use fubako_ui::{Palette, radius, space};
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::text::{Span, Wrapping};
use iced::widget::{
    Column, column, container, image, markdown, rich_text, row, scrollable, space as gap, span,
    svg, text,
};
use iced::{Background, Border, Color, ContentFit, Element, Font, Length, Padding, Theme, font};

use super::{Content, Listing};
use crate::app::thumbs::Thumb;
use crate::app::{App, Message, format, style};

const LABEL: f32 = 84.0;
/// The tallest a picture is drawn.
const TALLEST: f32 = 420.0;
/// The side of an icon in place of a picture.
const ICON: f32 = 128.0;

impl App {
    pub(in crate::app) fn glance(&self, width: f32) -> Element<'_, Message> {
        let palette = self.palette;
        let folder = &self.tab().folder;
        let content = if let Some(entry) = folder.only_selected() {
            self.glance_at(entry)
        } else {
            let (title, note) = match folder.selected_count() {
                0 => ("Nothing is selected", "Select a file to look into it."),
                _ => (
                    "Several files are selected",
                    "Select a single one to look into it.",
                ),
            };
            let words = column![
                style::icon(Icon::Preview, 32.0, palette.muted.scale_alpha(0.7)),
                text(title).size(14),
                text(note).size(12).color(palette.muted),
            ]
            .spacing(space::S)
            .align_x(iced::Alignment::Center);
            container(words)
                .padding(space::L)
                .center(Length::Fill)
                .into()
        };
        container(content)
            .width(width)
            .height(Length::Fill)
            .style(style::side(palette))
            .into()
    }

    fn glance_at<'a>(&'a self, entry: &'a Entry) -> Element<'a, Message> {
        let palette = self.palette;
        let found = self.glance.content.as_ref();
        let name = plain(&entry.name).into_owned();
        let color = distinct(palette.text, &name);
        let title = text(name)
            .size(15)
            .color(color)
            .wrapping(Wrapping::WordOrGlyph)
            .font(Font {
                weight: font::Weight::Semibold,
                ..Font::DEFAULT
            });
        let mut head = column![title, self.glance_facts(entry)].spacing(space::M);
        if let Some(Content::Failed(words)) = found {
            head = head.push(note(words, palette));
        }
        let more = |whole: &bool| (!whole).then(|| note("This is only the beginning.", palette));
        let body: Element<'a, Message> = match found {
            // These have the whole height, and scroll in it.
            Some(Content::Text { pieces, whole }) => {
                let shown = code(pieces, palette);
                let page = page(shown, palette, is_code(pieces)).height(Length::Fill);
                let above = head.push(more(whole));
                return column![above, page]
                    .spacing(space::M)
                    .padding(space::M)
                    .into();
            }
            Some(Content::Markdown { items, whole }) => {
                let head = head.push(more(whole));
                column![head, words(items, self)].spacing(space::L).into()
            }
            Some(Content::Archive(listing)) => column![head, tree(listing, palette)]
                .spacing(space::L)
                .into(),
            _ => column![self.glance_picture(entry), head]
                .spacing(space::L)
                .into(),
        };
        let body = container(body).padding(space::M).width(Length::Fill);
        scrollable(body)
            .style(style::scroller(palette))
            .height(Length::Fill)
            .into()
    }

    /// A picture of the file: the one found, its thumbnail until then, or its icon.
    fn glance_picture<'a>(&'a self, entry: &'a Entry) -> Element<'a, Message> {
        let found = match &self.glance.content {
            Some(Content::Picture(thumb, _) | Content::Audio(_, Some(thumb))) => Some(thumb),
            Some(_) => None,
            None => self.thumb(entry),
        };
        let picture: Element<'a, Message> = if let Some(thumb) = found {
            shown(thumb, self.thumbs.scale)
        } else {
            let art = self.art(entry).handle(ICON);
            svg(art).width(ICON).height(ICON).into()
        };
        container(picture).center_x(Length::Fill).into()
    }

    fn glance_facts<'a>(&self, entry: &Entry) -> Element<'a, Message> {
        let palette = self.palette;
        let facts = facts(entry, self.glance.content.as_ref());
        let rows = facts.into_iter().map(|(label, value)| {
            let value = plain(&value).into_owned();
            let color = distinct(palette.text, &value);
            row![
                text(label).size(12).color(palette.muted).width(LABEL),
                text(value)
                    .size(12)
                    .color(color)
                    .wrapping(Wrapping::WordOrGlyph)
                    .width(Length::Fill),
            ]
            .spacing(space::S)
            .into()
        });
        Column::with_children(rows).spacing(space::XS + 2.0).into()
    }
}

fn facts(entry: &Entry, found: Option<&Content>) -> Vec<(&'static str, String)> {
    let mut facts = vec![("Kind", format::kind(entry))];
    let mut fact = |label, value: Option<String>| facts.extend(value.map(|value| (label, value)));
    if let Some(link) = &entry.link {
        fact("Leads to", Some(link.target.display().to_string()));
    }
    fact("Size", entry.size.map(format::size));
    match found {
        Some(Content::Folder(amount, whole)) => {
            fact("Holds", Some(format::amount(*amount, true, *whole)));
        }
        Some(Content::Picture(_, Some((width, height)))) => {
            fact("Pixels", Some(format!("{width} × {height}")));
        }
        Some(Content::Archive(listing)) => {
            let files = format::count(listing.files, "file");
            let size = (listing.bytes > 0).then(|| format!(", {}", format::size(listing.bytes)));
            fact(
                "Holds",
                Some(format!("{files}{}", size.unwrap_or_default())),
            );
        }
        Some(Content::Audio(audio, _)) => {
            let Audio {
                title,
                artist,
                album,
                year,
                genre,
                length,
                bitrate,
                ..
            } = audio.as_ref();
            fact("Title", title.clone());
            fact("Artist", artist.clone());
            fact("Album", album.clone());
            fact("Year", year.map(|year| year.to_string()));
            fact("Genre", genre.clone());
            fact("Length", length.map(format::clock));
            fact("Bit rate", bitrate.map(|rate| format!("{rate} kbit/s")));
        }
        _ => {}
    }
    fact("Modified", entry.modified.map(format::date));
    let trashed = entry.trashed.as_ref();
    fact("Was at", trashed.map(|it| it.from.display().to_string()));
    // Recent files are all over the place.
    let elsewhere = entry.target.as_ref().and_then(Location::parent);
    fact("In", elsewhere.map(|folder| folder.display()));
    facts
}

fn note<'a>(words: &str, palette: Palette) -> Element<'a, Message> {
    let color = distinct(palette.muted, words);
    text(words.to_owned()).size(12).color(color).into()
}

/// A picture as large as the preview is wide, but not blown up.
fn shown<'a>(thumb: &Thumb, scale: f32) -> Element<'a, Message> {
    #[allow(clippy::cast_precision_loss)] // at most some thousands
    let (width, height) = (thumb.width as f32 / scale, thumb.height as f32 / scale);
    let shrink = (TALLEST / height.max(1.0)).min(1.0);
    // The box may be narrower than this, and then the picture is smaller still.
    container(
        image(thumb.handle.clone())
            .content_fit(ContentFit::Contain)
            .width(Length::Fill),
    )
    .max_width((width * shrink).max(1.0))
    .into()
}

/// Text on ground of its own, which scrolls to the side too if it is `wide`.
fn page(
    content: Element<'_, Message>,
    palette: Palette,
    wide: bool,
) -> container::Container<'_, Message> {
    let bar = Scrollbar::new().width(8).scroller_width(6);
    let direction = if wide {
        Direction::Both {
            vertical: bar,
            horizontal: bar,
        }
    } else {
        Direction::Vertical(bar)
    };
    let scrolled = scrollable(container(content).padding(space::S + 2.0))
        .direction(direction)
        .style(style::scroller(palette))
        .width(Length::Fill)
        .height(Length::Fill);
    container(scrolled)
        .width(Length::Fill)
        .clip(true)
        .style(ground(palette))
}

fn ground(palette: Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(palette.background)),
        border: Border {
            color: palette.border,
            width: 1.0,
            radius: radius::CONTROL.into(),
        },
        ..container::Style::default()
    }
}

fn code(pieces: &[Colored], palette: Palette) -> Element<'_, Message> {
    let spans: Vec<Span<'_, ()>> = pieces
        .iter()
        .map(|piece| {
            let color = piece.color.map_or(palette.text, |[red, green, blue]| {
                let color = Color::from_rgb8(red, green, blue);
                readable(color, palette.background, palette.text)
            });
            span(piece.text.as_str()).color(color)
        })
        .collect();
    rich_text(spans)
        .size(12)
        .font(Font::MONOSPACE)
        .wrapping(if is_code(pieces) {
            Wrapping::None
        } else {
            Wrapping::WordOrGlyph
        })
        .into()
}

/// Lines of code stay as they are, and those of a letter fit the preview.
fn is_code(pieces: &[Colored]) -> bool {
    pieces.iter().any(|piece| piece.color.is_some())
}

fn words<'a>(items: &'a [markdown::Item], app: &App) -> Element<'a, Message> {
    let palette = app.palette;
    let mut looks = markdown::Style::from_palette(app.theme.palette());
    looks.inline_code_color = palette.text;
    looks.inline_code_highlight.background = Background::Color(palette.surface[2]);
    looks.link_color = readable(palette.accent, palette.surface[0], palette.text);
    let settings = markdown::Settings::with_text_size(13, looks);
    markdown::view_with(items, settings, &Viewer { palette })
}

/// Draws Markdown as iced does, but for code, which it has on black in every theme.
#[derive(Debug, Clone, Copy)]
struct Viewer {
    palette: Palette,
}

impl<'a> markdown::Viewer<'a, Message> for Viewer {
    fn on_link_click(link: markdown::Uri) -> Message {
        Message::LinkFollowed(link)
    }

    fn code_block(
        &self,
        _settings: markdown::Settings,
        _language: Option<&'a str>,
        code: &'a str,
        _lines: &'a [markdown::Text],
    ) -> Element<'a, Message> {
        let palette = self.palette;
        let color = distinct(palette.text, code);
        let code = text(code.trim_end())
            .size(12)
            .color(color)
            .font(Font::MONOSPACE)
            .wrapping(Wrapping::None);
        let bar = Scrollbar::new().width(4).scroller_width(4);
        let scrolled = scrollable(container(code).padding(space::S + 2.0))
            .direction(Direction::Horizontal(bar))
            .style(style::scroller(palette));
        container(scrolled)
            .width(Length::Fill)
            .style(ground(palette))
            .into()
    }
}

fn tree<'a>(listing: &Listing, palette: Palette) -> Element<'a, Message> {
    const INDENT: f32 = 14.0;
    let rows = listing.rows.iter().map(|item| {
        #[allow(clippy::cast_precision_loss)] // deeper ones would be out of sight
        let indent = INDENT * item.depth.min(12) as f32;
        let icon = if item.folder {
            Icon::Folder
        } else {
            Icon::File
        };
        let color = distinct(palette.text, &item.name);
        let name = text(item.name.clone())
            .size(12)
            .color(color)
            .wrapping(Wrapping::None);
        let size = if item.folder || item.size == 0 {
            String::new()
        } else {
            format::size(item.size)
        };
        let size_color = distinct(palette.muted, &size);
        row![
            gap().width(indent),
            style::icon(icon, 14.0, palette.muted),
            container(name).clip(true).width(Length::Fill),
            text(size)
                .size(11)
                .color(size_color)
                .wrapping(Wrapping::None),
        ]
        .spacing(space::S)
        .align_y(iced::Alignment::Center)
        .into()
    });
    let mut tree = Column::with_children(rows).spacing(space::XS);
    if listing.is_cut() {
        tree = tree.push(
            container(note("There is more in it.", palette)).padding(Padding::default().top(4.0)),
        );
    }
    tree.into()
}
